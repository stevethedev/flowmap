//! A project: the folder the person opened and its use cases, read from
//! `.flowmap/use-cases.toml`. The folder is untrusted: every path in the file must name
//! something inside it, and nothing from it is executed.

use flowmap_core::Entry;
use flowmap_core::catalog::{Catalog, Teach};
use flowmap_core::flow::Names;
use flowmap_core::groups::{GroupProblem, Groups};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

pub(crate) const CONFIG: &str = ".flowmap/use-cases.toml";
/// The project's additions to the built-in catalog, if any (spec: Rule 6).
pub(crate) const CATALOG: &str = ".flowmap/catalog.toml";
/// Names given to data in the app, one table per use case (spec: Rule 2.11). Flowmap
/// writes this file; it holds only `"box=local" = "name"` pairs.
pub(crate) const NAMES: &str = ".flowmap/names.toml";
/// Children of folders named as one box (spec: Rule 10.6). People write this file.
pub(crate) const GROUPS: &str = ".flowmap/groups.toml";
const MAX_CONFIG: u64 = 256 * 1024;
/// The `.flowmap/` file format this Flowmap reads. A file may say `version = 1` at the top;
/// a newer version is refused rather than misread (design: Config).
pub(crate) const FORMAT: i64 = 1;

/// One use case, as written in `use-cases.toml`:
///
/// ```toml
/// [export-png]
/// title = "Export as PNG"
/// source = "packages/excalidraw"
/// tsconfig = "tsconfig.json"
/// entry = "components/ImageExportDialog.tsx#ImageExportModal"
/// actor = "User"
/// event = "Click"
/// site = "components/ImageExportDialog.tsx:438"
/// ```
/// `language = "typescript"` names the code's language; left out, the language that reads the entry's file.
/// Unknown keys are refused by the flattened entry.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct UseCase {
    #[serde(default)]
    pub title: Option<String>,
    /// The analyzed folder, relative to the project.
    #[serde(default = "here")]
    pub source: String,
    /// For Tier 2, relative to the project.
    #[serde(default)]
    pub tsconfig: Option<String>,
    #[serde(flatten)]
    pub entry: Entry,
}

fn here() -> String {
    ".".into()
}

impl UseCase {
    /// The use case's entry and site from the project's root, with its event and actor, so two use
    /// cases match only when they name the same function, handler, event and actor, whatever their `source`.
    pub(crate) fn root_key(&self) -> String {
        root_key(&self.source, &self.entry)
    }
}

/// `entry`'s `file#function` and site `file:…`, their files joined to `source` and written from
/// the project's root (no `.` or `..` parts, `/` between parts), then its event and actor: one
/// element's Click and Blur are two use cases.
pub(crate) fn root_key(source: &str, entry: &Entry) -> String {
    let rooted = |file: &str| {
        let mut parts = Vec::new();
        for c in Path::new(source).join(file).components() {
            match c {
                Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
                Component::ParentDir => {
                    parts.pop();
                }
                Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
            }
        }
        parts.join("/")
    };
    let joined = |text: &str, sep: char| match text.split_once(sep) {
        Some((file, rest)) => format!("{}{sep}{rest}", rooted(file)),
        None => rooted(text),
    };
    let site = entry.site.as_deref().map(|s| joined(s, ':'));
    format!("{}|{site:?}|{:?}|{:?}", joined(&entry.entry, '#'), entry.event, entry.actor)
}

#[derive(Clone, Debug, Serialize, ts_rs::TS)]
pub(crate) struct UseCaseSummary {
    pub id: String,
    pub title: String,
    pub entry: String,
    pub actor: String,
}

pub(crate) struct Project {
    pub root: PathBuf,
    pub name: String,
    pub cases: BTreeMap<String, UseCase>,
    /// The built-in catalog with the project's entries added.
    pub catalog: Catalog,
    /// Each use case's names from `names.toml`.
    pub names: BTreeMap<String, Names>,
    /// The groups in `groups.toml`, their parents folders of the project.
    pub groups: Groups,
}

#[derive(Debug)]
pub(crate) enum ProjectError {
    NoConfig,
    Io(String),
    Config(String),
    Outside(String),
}

impl std::fmt::Display for ProjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoConfig => write!(f, "no {CONFIG} in this folder"),
            Self::Io(e) | Self::Config(e) => write!(f, "{e}"),
            Self::Outside(p) => write!(f, "{CONFIG}: `{p}` is not inside the project"),
        }
    }
}

impl From<std::fmt::Error> for ProjectError {
    fn from(e: std::fmt::Error) -> Self {
        Self::Io(format!("writing {CONFIG}: {e}"))
    }
}

/// A config file's text: `None` when it is absent. It must be a plain file (a symlink
/// could point anywhere) of at most 256 KB, in a `.flowmap/` that is a plain folder too: a
/// missing folder is no file, a link or anything else there is an error.
fn read_config(path: &Path) -> Result<Option<String>, ProjectError> {
    let Some(folder) = path.parent() else {
        return Err(ProjectError::Config(format!("{}: not in a settings folder", path.display())));
    };
    match std::fs::symlink_metadata(folder) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(ProjectError::Config(".flowmap: must be a plain folder".into())),
        Err(_) => return Ok(None),
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Ok(None);
    };
    if !meta.is_file() {
        return Err(ProjectError::Config(format!("{}: must be a plain file", path.display())));
    }
    if meta.len() > MAX_CONFIG {
        return Err(ProjectError::Config(format!("{}: larger than 256 KB", path.display())));
    }
    std::fs::read_to_string(path).map(Some).map_err(|e| ProjectError::Io(e.to_string()))
}

/// Whether `id` is a key the file keeps for itself, never a use case: `version`, its format.
pub(crate) fn is_reserved(id: &str) -> bool {
    id == "version"
}

/// Writes a config file through a temporary file and a rename, refusing text over the 256 KB
/// `read_config` takes, so Flowmap never writes a file it would then refuse to read. `name`
/// is the file as the person knows it, for messages.
fn write_config(path: &Path, name: &str, text: &str) -> Result<(), ProjectError> {
    if u64::try_from(text.len()).map_or(true, |n| n > MAX_CONFIG) {
        return Err(ProjectError::Config(format!("{name}: would be larger than 256 KB")));
    }
    crate::write_atomic(path, text).map_err(|e| ProjectError::Io(format!("{name}: {e}")))
}

/// Adds use case tables, each `(id, table)`, to `use-cases.toml` in one write.
///
/// `.flowmap/` and the file are made if needed. The new tables go after what is there, so the
/// person's comments and order stay; the file is written through a temporary file and a
/// rename. `.flowmap` may not be a link. When any id is already a use case, comes twice, or is
/// reserved (`version`), nothing is written.
pub(crate) fn append_use_cases(root: &Path, tables: &[(&str, &str)]) -> Result<(), ProjectError> {
    let root = settings_root(root)?;
    let path = root.join(CONFIG);
    let mut text = read_config(&path)?.unwrap_or_default();
    let mut ids: std::collections::BTreeSet<String> = if text.is_empty() {
        writeln!(text, "version = {FORMAT}")?;
        std::collections::BTreeSet::new()
    } else {
        let existing: toml::Table = toml::from_str(&text).map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
        existing.keys().cloned().collect()
    };
    for (id, table) in tables {
        if is_reserved(id) {
            return Err(ProjectError::Config(format!("{CONFIG}: `{id}` names the file's format, not a use case")));
        }
        if !ids.insert((*id).to_owned()) {
            return Err(ProjectError::Config(format!("{CONFIG}: `{id}` is already a use case")));
        }
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
        text.push_str(table);
    }
    // What is written must still read back.
    toml::from_str::<toml::Table>(&text).map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
    write_config(&path, CONFIG, &text)
}

/// Gives use case `id` a new title in `use-cases.toml`; the rest keeps its comments and order.
pub(crate) fn rename_use_case(root: &Path, id: &str, title: &str) -> Result<(), ProjectError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(ProjectError::Config("a use case needs a title".into()));
    }
    edit_use_cases(root, id, |doc| {
        // `[digest]` or `digest = { … }`: both read as a use case.
        if let Some(t) = doc.get_mut(id).and_then(toml_edit::Item::as_table_like_mut) {
            set_keeping_decor(t, "title", title);
        }
        Ok(())
    })
}

/// Sets `key` of `t` to `value`. A new value has no decor: the old one's keeps a comment after it.
fn set_keeping_decor(t: &mut dyn toml_edit::TableLike, key: &str, value: &str) {
    if let Some(v) = t.get_mut(key).and_then(toml_edit::Item::as_value_mut) {
        let decor = v.decor().clone();
        *v = value.into();
        *v.decor_mut() = decor;
    } else {
        t.insert(key, toml_edit::value(value));
    }
}

/// What a check saw of a use case: the folder, event, entry and site its candidates were found for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Checked<'a> {
    pub source: &'a str,
    pub event: Option<&'a str>,
    pub entry: &'a str,
    pub site: Option<&'a str>,
}

/// Points use case `id` at `entry` and `site` (none: no site), the rest as written. `was` is what
/// the person's check saw: when the file says otherwise now (a hand repair saved since, another
/// folder or event), nothing is written.
pub(crate) fn repoint_use_case(root: &Path, id: &str, was: &Checked<'_>, entry: &str, site: Option<&str>) -> Result<(), ProjectError> {
    edit_use_cases(root, id, |doc| {
        let Some(t) = doc.get_mut(id).and_then(toml_edit::Item::as_table_like_mut) else { return Ok(()) };
        let text = |k: &str| t.get(k).and_then(toml_edit::Item::as_str);
        // No `source` is the project's root, as `UseCase` reads it.
        let on_disk = (text("source").unwrap_or("."), text("event"), text("entry"), text("site"));
        if on_disk != (was.source, was.event, Some(was.entry), was.site) {
            return Err(ProjectError::Config(format!("{CONFIG}: use case `{id}` changed since it was checked; look again")));
        }
        set_keeping_decor(t, "entry", entry);
        match site {
            Some(s) => set_keeping_decor(t, "site", s),
            None => {
                t.remove("site");
            }
        }
        Ok(())
    })
}

/// Removes use case `id` from `use-cases.toml`, with the comment written above it.
pub(crate) fn remove_use_case(root: &Path, id: &str) -> Result<(), ProjectError> {
    edit_use_cases(root, id, |doc| {
        doc.remove(id);
        Ok(())
    })
}

/// Changes `use-cases.toml` where use case `id` is, in one write; nothing when `id` is not there.
/// `.flowmap` may not be a link.
fn edit_use_cases(
    root: &Path,
    id: &str,
    edit: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<(), ProjectError>,
) -> Result<(), ProjectError> {
    let path = settings_dir(root, false)?.join(CONFIG);
    let gone = || ProjectError::Config(format!("{CONFIG}: no use case `{id}`; look again"));
    let text = read_config(&path)?.ok_or_else(gone)?;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
    if !doc.get(id).is_some_and(toml_edit::Item::is_table_like) {
        return Err(gone());
    }
    edit(&mut doc)?;
    let text = doc.to_string();
    toml::from_str::<toml::Table>(&text).map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
    write_config(&path, CONFIG, &text)
}

/// The project root, canonical, with a plain `.flowmap/` folder in it, made if missing.
fn settings_root(root: &Path) -> Result<PathBuf, ProjectError> {
    settings_dir(root, true)
}

/// The project root, canonical, when `.flowmap/` in it is a plain folder and not a link
/// (a committed link could point anywhere, and a write through it would land there).
/// With `create`, a missing `.flowmap/` is made; without, it is an error.
pub(crate) fn settings_dir(root: &Path, create: bool) -> Result<PathBuf, ProjectError> {
    let root = root.canonicalize().map_err(|e| ProjectError::Io(format!("{}: {e}", root.display())))?;
    let dir = root.join(".flowmap");
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            return Err(ProjectError::Config(".flowmap: must be a plain folder".into()));
        }
        #[expect(clippy::create_dir, reason = "only .flowmap itself: the project root exists, and nothing above it is made")]
        Err(_) if create => std::fs::create_dir(&dir).map_err(|e| ProjectError::Io(format!(".flowmap: {e}")))?,
        Err(e) => return Err(ProjectError::Io(format!(".flowmap: {e}"))),
    }
    Ok(root)
}

/// Adds a taught entry to `catalog.toml` (design: Teaching Flowmap), creating `.flowmap/`
/// and the file if needed. As with use cases, the entry goes after what is there, and the
/// whole file must still read as a catalog before it is written.
pub(crate) fn append_catalog(root: &Path, entry: &str) -> Result<(), ProjectError> {
    let root = settings_root(root)?;
    let path = root.join(CATALOG);
    let mut text = read_config(&path)?.unwrap_or_default();
    if text.is_empty() {
        write!(text, "version = {FORMAT}\n\n")?;
    } else {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
    }
    text.push_str(entry);
    Catalog::parse(&text).map_err(|e| ProjectError::Config(format!("{CATALOG}: {e}")))?;
    write_config(&path, CATALOG, &text)
}

/// A group as the app writes it (design: Groups): `members` are a child's own name or a pattern of one, `parent`
/// a folder from the project's root (`Groups::project_parent`). Keys are written sorted, one per line.
pub(crate) struct GroupText<'a> {
    pub name: &'a str,
    pub note: Option<&'a str>,
    pub parent: &'a str,
    pub members: &'a [String],
}

impl GroupText<'_> {
    fn table(&self) -> toml_edit::Table {
        let mut t = toml_edit::Table::new();
        t.insert("members", toml_edit::value(self.members.iter().map(String::as_str).collect::<toml_edit::Array>()));
        t.insert("name", toml_edit::value(self.name.trim()));
        if let Some(note) = self.note.map(str::trim).filter(|n| !n.is_empty()) {
            t.insert("note", toml_edit::value(note));
        }
        t.insert("parent", toml_edit::value(self.parent));
        t
    }
}

/// The group a write changes: its place among the `[[group]]` tables, and the name and parent it had there when
/// the app read it. A write is refused when the table there says otherwise now.
pub(crate) struct GroupAt<'a> {
    pub index: usize,
    pub name: &'a str,
    pub parent: &'a str,
}

/// Adds a group after the others, making `.flowmap/` and `groups.toml` (`version = 1`) when missing.
pub(crate) fn append_group(root: &Path, group: &GroupText<'_>) -> Result<(), ProjectError> {
    edit_groups(root, true, |doc| {
        groups_of_doc(doc)?.push(group.table());
        Ok(())
    })
}

/// Writes `group` in place of the one `at` names, keeping the comment above it.
pub(crate) fn replace_group(root: &Path, at: &GroupAt<'_>, group: &GroupText<'_>) -> Result<(), ProjectError> {
    edit_groups(root, false, |doc| {
        let t = group_at(doc, at)?;
        let decor = t.decor().clone();
        *t = group.table();
        *t.decor_mut() = decor;
        Ok(())
    })
}

/// Takes the group `at` names out of `groups.toml`, with the comment written above it.
pub(crate) fn remove_group(root: &Path, at: &GroupAt<'_>) -> Result<(), ProjectError> {
    edit_groups(root, false, |doc| {
        group_at(doc, at)?;
        let tables = groups_of_doc(doc)?;
        tables.remove(at.index);
        if tables.is_empty() {
            doc.remove("group");
        }
        Ok(())
    })
}

/// The `[[group]]` tables of `groups.toml`, made when there are none.
fn groups_of_doc(doc: &mut toml_edit::DocumentMut) -> Result<&mut toml_edit::ArrayOfTables, ProjectError> {
    let not_tables = || ProjectError::Config(format!("{GROUPS}: `group` is not a list of tables"));
    if !as_sections(doc, "group") {
        return Err(not_tables());
    }
    if doc.get("group").is_none() {
        doc.insert("group", toml_edit::Item::ArrayOfTables(toml_edit::ArrayOfTables::new()));
    }
    doc.get_mut("group").and_then(toml_edit::Item::as_array_of_tables_mut).ok_or_else(not_tables)
}

/// The table of the group `at` names, if it still has the name and parent the app read.
fn group_at<'d>(doc: &'d mut toml_edit::DocumentMut, at: &GroupAt<'_>) -> Result<&'d mut toml_edit::Table, ProjectError> {
    let changed = || ProjectError::Config(format!("{GROUPS}: group `{}` changed since it was read; look again", at.name));
    let t = groups_of_doc(doc)?.get_mut(at.index).ok_or_else(changed)?;
    let field = |k: &str| t.get(k).and_then(toml_edit::Item::as_str).map(str::to_owned);
    let same_name = field("name").is_some_and(|n| n.trim() == at.name);
    let same_parent = field("parent").is_some_and(|p| p.trim_end_matches('/') == at.parent.trim_end_matches('/'));
    if same_name && same_parent { Ok(t) } else { Err(changed()) }
}

/// Changes `groups.toml` in one write; the result must read as groups (`Groups::parse`) or nothing is written.
/// `.flowmap` may not be a link. With `create`, a missing folder and file are made.
fn edit_groups(
    root: &Path,
    create: bool,
    edit: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<(), ProjectError>,
) -> Result<(), ProjectError> {
    let path = settings_dir(root, create)?.join(GROUPS);
    let text = match read_config(&path)? {
        Some(text) => text,
        None if create => format!("version = {FORMAT}\n"),
        None => return Err(ProjectError::Config(format!("{GROUPS}: there are no groups; look again"))),
    };
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| ProjectError::Config(format!("{GROUPS}: {e}")))?;
    edit(&mut doc)?;
    let text = doc.to_string();
    Groups::parse(&text).map_err(|e| ProjectError::Config(format!("{GROUPS}: {e}")))?;
    write_config(&path, GROUPS, &text)
}

/// One entry of a catalog as the app lists it (design: Teaching Flowmap, the catalog panel):
/// its table kind and place among that kind's tables, the key it matches, what Teach would
/// make of it (handlers and mutators are not taught), and its text with its comment.
#[derive(Clone, Debug, Serialize, ts_rs::TS)]
pub(crate) struct CatalogRow {
    pub kind: String,
    #[ts(type = "number")]
    pub index: usize,
    pub module: String,
    pub function: String,
    pub teach: Option<Teach>,
    pub text: String,
    /// Flowmap's own entry: shown, never edited.
    pub builtin: bool,
}

/// What names an entry: its `module` and `function`, or for an entry point of the file or jsx
/// form, none and its `files` or `props` pattern.
fn key_of(table: &toml_edit::Table) -> (&str, &str) {
    let field = |k: &str| table.get(k).and_then(toml_edit::Item::as_str);
    let function = field("function").or_else(|| field("files")).or_else(|| field("props"));
    (field("module").unwrap_or_default(), function.unwrap_or_default())
}

/// One entry written alone, comment and all, as a row shows it.
fn entry_text(kind: &str, table: &toml_edit::Table) -> String {
    let mut one = toml_edit::DocumentMut::new();
    let mut alone = toml_edit::ArrayOfTables::new();
    alone.push(table.clone());
    one.insert(kind, toml_edit::Item::ArrayOfTables(alone));
    one.to_string()
}

/// The rows of a catalog's text, in the order they are written.
fn rows_of(text: &str, builtin: bool) -> Result<Vec<CatalogRow>, ProjectError> {
    let doc: toml_edit::DocumentMut = text.parse().map_err(|e| ProjectError::Config(format!("{CATALOG}: {e}")))?;
    let mut rows = Vec::new();
    for (kind, item) in doc.iter() {
        // `sink = [{ … }]` reads as `[[sink]]` does. Such a key comes before every `[[…]]` header, so its
        // entries, which have no place of their own, go first.
        let (tables, inline) = match item.as_array_of_tables() {
            Some(tables) => (Cow::Borrowed(tables), false),
            None => match item.clone().into_array_of_tables() {
                Ok(tables) => (Cow::Owned(tables), true),
                Err(_not_tables) => continue,
            },
        };
        for (index, table) in tables.iter().enumerate() {
            let (module, function) = key_of(table);
            let text = entry_text(kind, table);
            let row = CatalogRow {
                kind: kind.to_owned(),
                index,
                module: module.to_owned(),
                function: function.to_owned(),
                teach: Teach::parse(&text).ok(),
                text: text.trim().to_owned(),
                builtin,
            };
            let at = if inline { isize::MIN.saturating_add_unsigned(rows.len()) } else { table.position().unwrap_or(isize::MAX) };
            rows.push((at, row));
        }
    }
    rows.sort_by_key(|(at, _)| *at);
    Ok(rows.into_iter().map(|(_, r)| r).collect())
}

/// The project's own catalog entries; none when it has no `catalog.toml`. A file that does
/// not read as a catalog is an error, as it is when the project is read: its entries never ran.
pub(crate) fn catalog_rows(root: &Path) -> Result<Vec<CatalogRow>, ProjectError> {
    let Some(text) = read_config(&root.join(CATALOG))? else { return Ok(Vec::new()) };
    Catalog::parse(&text).map_err(|e| ProjectError::Config(format!("{CATALOG}: {e}")))?;
    rows_of(&text, false)
}

/// Flowmap's built-in entries, as rows.
pub(crate) fn builtin_rows() -> Vec<CatalogRow> {
    flowmap_core::Languages::default()
        .builtin_catalog_texts()
        .into_iter()
        .flat_map(|text| rows_of(text, true).unwrap_or_default())
        .collect()
}

/// Removes one entry from `catalog.toml`, with the comment written above it; the rest
/// keeps its comments and order. `expect` is the entry's text as the person saw it (`CatalogRow::text`):
/// when the entry at that place no longer reads so, the file changed since it was listed, and nothing is removed.
pub(crate) fn remove_catalog_entry(root: &Path, kind: &str, index: usize, expect: &str) -> Result<(), ProjectError> {
    rewrite_catalog_entry(root, kind, index, expect, None)
}

/// Edits one entry: it is removed as `remove_catalog_entry` does and `entry` (one entry's
/// text, comment and all) goes after the rest, in one write. When the result does not read
/// as a catalog, the file is left as it was.
pub(crate) fn replace_catalog_entry(root: &Path, kind: &str, index: usize, expect: &str, entry: &str) -> Result<(), ProjectError> {
    rewrite_catalog_entry(root, kind, index, expect, Some(entry))
}

/// Writes an inline array (`sink = [{ … }]`) at `key` out as `[[sink]]` sections, which read the same. False when
/// `key` holds something other than tables, which is left as it was; true when it is missing.
fn as_sections(doc: &mut toml_edit::DocumentMut, key: &str) -> bool {
    let Some(item) = doc.get_mut(key) else { return true };
    if item.is_array_of_tables() {
        return true;
    }
    match std::mem::take(item).into_array_of_tables() {
        Ok(tables) => {
            *item = toml_edit::Item::ArrayOfTables(tables);
            true
        }
        Err(other) => {
            *item = other;
            false
        }
    }
}

fn rewrite_catalog_entry(root: &Path, kind: &str, index: usize, expect: &str, entry: Option<&str>) -> Result<(), ProjectError> {
    let path = settings_dir(root, false)?.join(CATALOG);
    let changed = || ProjectError::Config(format!("{CATALOG} changed on disk; look again"));
    let text = read_config(&path)?.ok_or_else(changed)?;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| ProjectError::Config(format!("{CATALOG}: {e}")))?;
    if !as_sections(&mut doc, kind) {
        return Err(changed());
    }
    let tables = doc.get_mut(kind).and_then(toml_edit::Item::as_array_of_tables_mut).ok_or_else(changed)?;
    let table = tables.get(index).ok_or_else(changed)?;
    // By its whole text, not its key: entries may share one (every `[[mutator]]` has none).
    if entry_text(kind, table).trim() != expect {
        return Err(changed());
    }
    tables.remove(index);
    if tables.is_empty() {
        doc.remove(kind);
    }
    // The new entry's own `[[kind]]` would redefine a kind written inline: that kind goes to sections too. An entry
    // that does not parse is left to `Catalog::parse` below, which says why.
    if let Some(Ok(new)) = entry.map(str::parse::<toml_edit::DocumentMut>) {
        for (key, _) in new.iter() {
            as_sections(&mut doc, key);
        }
    }
    let mut text = doc.to_string();
    if let Some(entry) = entry {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
        text.push_str(entry);
    }
    Catalog::parse(&text).map_err(|e| ProjectError::Config(format!("{CATALOG}: {e}")))?;
    write_config(&path, CATALOG, &text)
}

/// Reads `names.toml`: an optional `version`, then a table of names per use case.
fn read_names(text: &str) -> Result<BTreeMap<String, Names>, ProjectError> {
    let bad = |e: String| ProjectError::Config(format!("{NAMES}: {e}"));
    let mut table: toml::Table = toml::from_str(text).map_err(|e| bad(e.to_string()))?;
    match table.remove("version") {
        None => {}
        Some(toml::Value::Integer(v)) if v == FORMAT => {}
        Some(v) => {
            return Err(bad(format!("version {v} is not one this Flowmap reads ({FORMAT})")));
        }
    }
    let mut out = BTreeMap::new();
    for (case, v) in table {
        let toml::Value::Table(t) = v else {
            return Err(bad(format!("{case} must be a table")));
        };
        out.insert(case, Names::from_table(&t).map_err(bad)?);
    }
    Ok(out)
}

/// `names.toml` as Flowmap writes it: keys quoted, use cases and names in order.
fn write_names(names: &BTreeMap<String, Names>) -> Result<String, std::fmt::Error> {
    let q = |s: &str| toml::Value::String(s.to_owned()).to_string();
    let mut out = format!("# Names given to data in Flowmap. Each key is box=local: the datum that box calls that.\nversion = {FORMAT}\n");
    for (case, n) in names.iter().filter(|(_, n)| !n.0.is_empty()) {
        write!(out, "\n[{}]\n", q(case))?;
        for (k, v) in &n.0 {
            writeln!(out, "{} = {}", q(k), q(v))?;
        }
    }
    Ok(out)
}

/// Whether `path` is one of the project's settings files: a `.toml` file directly in
/// `<root>/.flowmap/`. Editing one re-reads the project (design: Teaching Flowmap).
pub(crate) fn is_config(root: &Path, path: &Path) -> bool {
    path.parent() == Some(root.join(".flowmap").as_path()) && path.extension().is_some_and(|e| e == "toml")
}

/// The catalog a folder at `root` reads: the built-ins and its own `catalog.toml`, if it has one.
/// A folder with a catalog and no use cases yet has no `Project`, and still reads its catalog.
pub(crate) fn catalog_of(root: &Path) -> Result<Catalog, ProjectError> {
    Ok(match read_config(&root.join(CATALOG))? {
        Some(t) => flowmap_core::builtin_catalog().with(Catalog::parse(&t).map_err(|e| ProjectError::Config(format!("{CATALOG}: {e}")))?),
        None => flowmap_core::builtin_catalog(),
    })
}

/// The groups a folder at `root` reads from its `groups.toml`, if it has one.
pub(crate) fn groups_of(root: &Path) -> Result<Groups, ProjectError> {
    Ok(match read_config(&root.join(GROUPS))? {
        Some(t) => Groups::parse(&t).map_err(|e| ProjectError::Config(format!("{GROUPS}: {e}")))?,
        None => Groups::default(),
    })
}

impl Project {
    /// What no longer holds of the project's groups: parents that are not plain folders of the project, and
    /// members that match nothing in them (spec: Rule 10.6). Folders are listed, never followed through a link.
    pub(crate) fn group_problems(&self) -> Vec<GroupProblem> {
        let children = |parent: &str| -> Option<Vec<String>> {
            let dir = if parent == "." { self.root.clone() } else { self.inside(parent.trim_end_matches('/')).ok()? };
            if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
                return None;
            }
            let entries = std::fs::read_dir(&dir).ok()?;
            Some(
                entries
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| !t.is_symlink()))
                    .filter_map(|e| e.file_name().to_str().map(str::to_owned))
                    .collect(),
            )
        };
        self.groups.check(&children)
    }

    /// Whether `other`, the same project read again, has the same use cases, catalog, names and groups.
    pub(crate) fn same_settings(&self, other: &Self) -> bool {
        self.analyzes_alike(other) && self.groups == other.groups
    }

    /// Whether `other` analyzes as this does: the same use cases, catalog and names. Groups only change
    /// which boxes are drawn, never what is found.
    pub(crate) fn analyzes_alike(&self, other: &Self) -> bool {
        self.cases == other.cases && self.catalog == other.catalog && self.names == other.names
    }

    pub(crate) fn open(root: &Path) -> Result<Self, ProjectError> {
        let root = root.canonicalize().map_err(|e| ProjectError::Io(format!("{}: {e}", root.display())))?;
        let config = root.join(CONFIG);
        let text = read_config(&config)?.ok_or(ProjectError::NoConfig)?;
        let mut table: toml::Table = toml::from_str(&text).map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
        match table.remove("version") {
            None => {}
            Some(toml::Value::Integer(v)) if v == FORMAT => {}
            Some(toml::Value::Integer(v)) if v > FORMAT => {
                return Err(ProjectError::Config(format!(
                    "{CONFIG}: version {v} is newer than this Flowmap reads ({FORMAT}); update Flowmap"
                )));
            }
            Some(v) => {
                return Err(ProjectError::Config(format!("{CONFIG}: version must be {FORMAT}, not {v}")));
            }
        }
        let cases: BTreeMap<String, UseCase> =
            toml::Value::Table(table).try_into().map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
        let catalog = catalog_of(&root)?;
        let names = match read_config(&root.join(NAMES))? {
            Some(t) => read_names(&t)?,
            None => BTreeMap::new(),
        };
        let groups = groups_of(&root)?;
        let name = root.file_name().map_or_else(|| "project".into(), |n| n.to_string_lossy().into_owned());
        let p = Self { root, name, cases, catalog, names, groups };
        for c in p.cases.values() {
            p.inside(&c.source)?;
            if let Some(t) = &c.tsconfig {
                p.inside(t)?;
            }
        }
        Ok(p)
    }

    /// Use case `id` as it reads back from `use-cases.toml`, its paths checked. Nothing else is
    /// read, so a broken catalog or names file, or another case's path, does not lose a case
    /// just written; the watcher reports those when it reads the project again.
    pub(crate) fn read_use_case(&self, id: &str) -> Result<UseCase, ProjectError> {
        let text = read_config(&self.root.join(CONFIG))?.ok_or(ProjectError::NoConfig)?;
        let mut table: toml::Table = toml::from_str(&text).map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
        let value = table.remove(id).ok_or_else(|| ProjectError::Config(format!("{CONFIG}: no use case `{id}`")))?;
        let case: UseCase = value.try_into().map_err(|e| ProjectError::Config(format!("{CONFIG}: {id}: {e}")))?;
        self.inside(&case.source)?;
        if let Some(t) = &case.tsconfig {
            self.inside(t)?;
        }
        Ok(case)
    }

    /// `rel` resolved inside the project, following no way out: no absolute paths, no `..`,
    /// and no symlink that leads elsewhere.
    pub(crate) fn inside(&self, rel: &str) -> Result<PathBuf, ProjectError> {
        let outside = || ProjectError::Outside(rel.to_owned());
        let path = Path::new(rel);
        if path.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
            return Err(outside());
        }
        let full = self.root.join(path).canonicalize().map_err(|e| ProjectError::Io(format!("{rel}: {e}")))?;
        if full.starts_with(&self.root) { Ok(full) } else { Err(outside()) }
    }

    /// Names the datum known by `key` in `case` (`None` gives it back its code's name),
    /// drops older keys for the same datum (`others`), and saves `names.toml` through a
    /// temporary file and a rename. The names change only once the file is written.
    pub(crate) fn set_name(&mut self, case: &str, key: &str, others: &[String], name: Option<&str>) -> Result<(), ProjectError> {
        let mut names = self.names.clone();
        let entry = names.entry(case.to_owned()).or_default();
        for k in others {
            entry.0.remove(k);
        }
        if let Some(n) = name {
            entry.0.insert(key.to_owned(), n.to_owned());
        }
        // The folder must be the project's own: `.flowmap` itself may not lead elsewhere.
        let dir = self.inside(".flowmap")?;
        write_config(&dir.join("names.toml"), NAMES, &write_names(&names)?)?;
        self.names = names;
        Ok(())
    }

    pub(crate) fn summaries(&self) -> Vec<UseCaseSummary> {
        self.cases
            .iter()
            .map(|(id, c)| UseCaseSummary {
                id: id.clone(),
                title: c.title.clone().unwrap_or_else(|| id.clone()),
                entry: c.entry.entry.clone(),
                actor: c.entry.actor.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(config: &str) -> (PathBuf, Result<Project, ProjectError>) {
        // One folder per call: the tests run in parallel.
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("flowmap-app-test-{}-{n}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(dir.join(".flowmap")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join(CONFIG), config).unwrap();
        let p = Project::open(&dir);
        (dir, p)
    }

    #[test]
    fn a_use_case_is_keyed_from_the_project_root() {
        let case = |source: &str, entry: &str, site: Option<&str>| UseCase {
            title: None,
            source: source.into(),
            tsconfig: None,
            entry: Entry { entry: entry.into(), actor: "Client".into(), event: None, site: site.map(Into::into), language: None },
        };
        let a = case("apps/a", "routes.ts#handler", Some("routes.ts:12"));
        let b = case("apps/b", "routes.ts#handler", Some("routes.ts:12"));
        assert_ne!(a.root_key(), b.root_key());
        let here = case(".", "apps/a/routes.ts#handler", Some("apps/a/routes.ts:12"));
        let dot = case("./apps/a", "./routes.ts#handler", Some("./routes.ts:12"));
        assert_eq!(here.root_key(), a.root_key());
        assert_eq!(dot.root_key(), a.root_key());
        let up = case("apps/b/../a", "routes.ts#handler", Some("routes.ts:12"));
        assert_eq!(up.root_key(), a.root_key());
        // One element's events, and one site's actors, are each their own use case.
        let with = |event: Option<&str>, actor: &str| UseCase {
            entry: Entry { event: event.map(Into::into), actor: actor.into(), ..a.entry.clone() },
            ..a.clone()
        };
        assert_ne!(with(Some("Click"), "User").root_key(), with(Some("Blur"), "User").root_key());
        assert_ne!(with(None, "User").root_key(), with(None, "Operator").root_key());
        assert_eq!(with(Some("Click"), "User").root_key(), with(Some("Click"), "User").root_key());
    }

    #[test]
    fn reads_use_cases_and_refuses_paths_outside() {
        let (dir, p) = project("[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\nevent = \"Click\"\n");
        let p = p.unwrap();
        assert_eq!(p.summaries()[0].title, "save");
        p.inside("src").unwrap();
        p.inside("../etc").unwrap_err();
        p.inside("/etc").unwrap_err();
        drop(std::fs::remove_dir_all(dir));

        let (dir, p) = project("[x]\nsource = \"..\"\nentry = \"a.ts#f\"\nactor = \"Host\"\n");
        assert!(matches!(p, Err(ProjectError::Outside(_))));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_use_case_may_name_its_language() {
        let (dir, p) = project("[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\nlanguage = \"typescript\"\n");
        assert_eq!(p.unwrap().cases["save"].entry.language.as_deref(), Some("typescript"));
        drop(std::fs::remove_dir_all(dir));
        // Left out, the entry's file says.
        let (dir, p) = project("[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n");
        assert_eq!(p.unwrap().cases["save"].entry.language, None);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_suggested_use_case_is_appended_and_read() {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("flowmap-app-append-{}-{n}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let table = "[stage]\nsource = \"src\"\nentry = \"a.ts#S.handle\"\nactor = \"Queue\"\n";
        append_use_cases(&dir, &[("stage", table)]).unwrap();
        let p = Project::open(&dir).unwrap();
        assert_eq!(p.cases["stage"].entry.actor, "Queue");
        // A second table keeps the first, and the same id twice is refused.
        let more = "[route]\nsource = \"src\"\nentry = \"r.ts#routes\"\nactor = \"Client\"\nsite = \"r.ts:/x\"\n";
        append_use_cases(&dir, &[("route", more)]).unwrap();
        assert_eq!(Project::open(&dir).unwrap().cases.len(), 2);
        append_use_cases(&dir, &[("route", more)]).unwrap_err();
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn version_is_never_a_use_case_id() {
        // No `version = 1` line: `[version]` would be written, and the project would no longer open.
        let (dir, _) = project("[a]\nsource = \"src\"\nentry = \"a.ts#a\"\nactor = \"Host\"\n");
        let table = "[version]\nsource = \"src\"\nentry = \"a.ts#v\"\nactor = \"Host\"\n";
        append_use_cases(&dir, &[("version", table)]).unwrap_err();
        assert_eq!(Project::open(&dir).unwrap().cases.len(), 1);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn several_use_cases_are_added_in_one_write_or_none_are() {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("flowmap-app-bulk-{}-{n}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let table = |id: &str| format!("[{id}]\nsource = \"src\"\nentry = \"a.ts#{id}\"\nactor = \"Client\"\n");
        let (a, b) = (table("a"), table("b"));
        append_use_cases(&dir, &[("a", a.as_str()), ("b", b.as_str())]).unwrap();
        assert_eq!(Project::open(&dir).unwrap().cases.len(), 2);
        // One already there, or the same id twice: nothing is written.
        let c = table("c");
        let before = std::fs::read_to_string(dir.join(CONFIG)).unwrap();
        append_use_cases(&dir, &[("c", c.as_str()), ("a", a.as_str())]).unwrap_err();
        append_use_cases(&dir, &[("c", c.as_str()), ("c", c.as_str())]).unwrap_err();
        assert_eq!(std::fs::read_to_string(dir.join(CONFIG)).unwrap(), before);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_use_case_is_renamed_or_removed_with_the_rest_kept_as_written() {
        let config = "version = 1\n\n# The save button.\n[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n\n\
                      # Nightly.\n[digest]\ntitle = \"Digest\" # runs after backup\nsource = \"src\"\n\
                      entry = \"jobs.ts#main\"\nactor = \"Queue\"\nsite = \"jobs.ts:digest\"\n";
        let (dir, _) = project(config);
        rename_use_case(&dir, "save", "Save the drawing").unwrap();
        rename_use_case(&dir, "digest", "Nightly \"digest\"").unwrap();
        let p = Project::open(&dir).unwrap();
        assert_eq!(p.cases["save"].title.as_deref(), Some("Save the drawing"));
        assert_eq!(p.cases["digest"].title.as_deref(), Some("Nightly \"digest\""));
        let text = std::fs::read_to_string(dir.join(CONFIG)).unwrap();
        assert!(text.contains("# The save button.\n[save]") && text.contains("# Nightly.\n[digest]"), "{text}");
        // A comment after the title stays with it.
        assert!(text.contains("title = 'Nightly \"digest\"' # runs after backup\n"), "{text}");
        // A blank title, or a use case not there, changes nothing.
        rename_use_case(&dir, "save", "  ").unwrap_err();
        rename_use_case(&dir, "gone", "x").unwrap_err();
        assert_eq!(std::fs::read_to_string(dir.join(CONFIG)).unwrap(), text);
        remove_use_case(&dir, "save").unwrap();
        let text = std::fs::read_to_string(dir.join(CONFIG)).unwrap();
        assert!(!text.contains("save") && text.contains("# Nightly.\n[digest]"), "{text}");
        assert_eq!(Project::open(&dir).unwrap().cases.keys().collect::<Vec<_>>(), ["digest"]);
        remove_use_case(&dir, "save").unwrap_err();
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_use_case_is_re_pointed_with_its_site_set_or_dropped() {
        let config = "# Nightly.\n[digest]\ntitle = \"Digest\"\nsource = \"src\"\nentry = \"jobs.ts#main\" # moved in May\n\
                      actor = \"Queue\"\nsite = \"jobs.ts:12\" # line site\n";
        let (dir, _) = project(config);
        repoint_use_case(&dir, "digest", &checked("src", None, "jobs.ts#main", Some("jobs.ts:12")), "jobs.ts#main", Some("jobs.ts:digest"))
            .unwrap();
        let c = &Project::open(&dir).unwrap().cases["digest"];
        assert_eq!((c.entry.entry.as_str(), c.entry.site.as_deref()), ("jobs.ts#main", Some("jobs.ts:digest")));
        // A comment after a value stays with the new one.
        let text = std::fs::read_to_string(dir.join(CONFIG)).unwrap();
        assert!(text.contains("entry = \"jobs.ts#main\" # moved in May\n"), "{text}");
        assert!(text.contains("site = \"jobs.ts:digest\" # line site\n"), "{text}");
        repoint_use_case(&dir, "digest", &checked("src", None, "jobs.ts#main", Some("jobs.ts:digest")), "now/jobs.ts#run", None).unwrap();
        let c = &Project::open(&dir).unwrap().cases["digest"];
        assert_eq!((c.entry.entry.as_str(), c.entry.site.as_deref()), ("now/jobs.ts#run", None));
        let text = std::fs::read_to_string(dir.join(CONFIG)).unwrap();
        assert!(text.starts_with("# Nightly.\n[digest]\ntitle = \"Digest\""), "{text}");
        repoint_use_case(&dir, "gone", &checked("src", None, "a.ts#x", None), "a.ts#x", None).unwrap_err();
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_re_point_refuses_a_use_case_changed_on_disk() {
        let config = "[digest]\nsource = \"src\"\nentry = \"jobs.ts#fixed\"\nactor = \"Queue\"\nsite = \"jobs.ts:12\"\n";
        let (dir, _) = project(config);
        // What was checked said `jobs.ts#main`; a hand repair on disk since says otherwise.
        repoint_use_case(&dir, "digest", &checked("src", None, "jobs.ts#main", Some("jobs.ts:12")), "jobs.ts#run", None).unwrap_err();
        repoint_use_case(&dir, "digest", &checked("src", None, "jobs.ts#fixed", None), "jobs.ts#run", None).unwrap_err();
        assert_eq!(std::fs::read_to_string(dir.join(CONFIG)).unwrap(), config);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_re_point_refuses_a_use_case_whose_source_or_event_changed_on_disk() {
        let config = "[save]\nsource = \"src\"\nentry = \"App.tsx#App\"\nactor = \"User\"\nevent = \"Click\"\nsite = \"App.tsx:4\"\n";
        let (dir, _) = project(config);
        // The check read another folder, or another event, than the file names now.
        repoint_use_case(&dir, "save", &checked("other", Some("Click"), "App.tsx#App", Some("App.tsx:4")), "App.tsx#App", None)
            .unwrap_err();
        repoint_use_case(&dir, "save", &checked("src", Some("Submit"), "App.tsx#App", Some("App.tsx:4")), "App.tsx#App", None).unwrap_err();
        repoint_use_case(&dir, "save", &checked("src", None, "App.tsx#App", Some("App.tsx:4")), "App.tsx#App", None).unwrap_err();
        assert_eq!(std::fs::read_to_string(dir.join(CONFIG)).unwrap(), config);
        // No `source` on disk is the project's root.
        let (dir2, _) = project("[save]\nentry = \"App.tsx#App\"\nactor = \"User\"\n");
        repoint_use_case(&dir2, "save", &checked("src", None, "App.tsx#App", None), "App.tsx#Other", None).unwrap_err();
        repoint_use_case(&dir2, "save", &checked(".", None, "App.tsx#App", None), "App.tsx#Other", None).unwrap();
        repoint_use_case(&dir, "save", &checked("src", Some("Click"), "App.tsx#App", Some("App.tsx:4")), "App.tsx#App", None).unwrap();
        drop(std::fs::remove_dir_all(dir));
        drop(std::fs::remove_dir_all(dir2));
    }

    /// What a check saw of a use case, for a re-point.
    fn checked<'a>(source: &'a str, event: Option<&'a str>, entry: &'a str, site: Option<&'a str>) -> Checked<'a> {
        Checked { source, event, entry, site }
    }

    #[test]
    fn an_inline_table_use_case_is_re_pointed_too() {
        let config =
            "digest = { title = \"Digest\", source = \"src\", entry = \"jobs.ts#main\", actor = \"Queue\", site = \"jobs.ts:12\" }\n";
        let (dir, _) = project(config);
        repoint_use_case(&dir, "digest", &checked("src", None, "jobs.ts#main", Some("jobs.ts:12")), "jobs.ts#main", Some("jobs.ts:digest"))
            .unwrap();
        let c = &Project::open(&dir).unwrap().cases["digest"];
        assert_eq!((c.entry.entry.as_str(), c.entry.site.as_deref()), ("jobs.ts#main", Some("jobs.ts:digest")));
        repoint_use_case(&dir, "digest", &checked("src", None, "jobs.ts#main", Some("jobs.ts:digest")), "now/jobs.ts#run", None).unwrap();
        let c = &Project::open(&dir).unwrap().cases["digest"];
        assert_eq!((c.entry.entry.as_str(), c.entry.site.as_deref()), ("now/jobs.ts#run", None));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn an_inline_table_use_case_is_renamed_or_removed() {
        let config = "save = { source = \"src\", entry = \"app.ts#onSave\", actor = \"User\" }\n\
                      digest = { source = \"src\", entry = \"jobs.ts#main\", actor = \"Queue\" }\n";
        let (dir, p) = project(config);
        assert_eq!(p.unwrap().cases.len(), 2);
        rename_use_case(&dir, "digest", "Nightly digest").unwrap();
        assert_eq!(Project::open(&dir).unwrap().cases["digest"].title.as_deref(), Some("Nightly digest"));
        remove_use_case(&dir, "digest").unwrap();
        assert_eq!(Project::open(&dir).unwrap().cases.keys().collect::<Vec<_>>(), ["save"]);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn names_are_saved_and_read_back() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, p) = project(case);
        let mut p = p.unwrap();
        p.set_name("save", "app.ts#onSave=r", &[], Some("receipt")).unwrap();
        p.set_name("save", "app.ts#onSave=d", &[], Some("draft")).unwrap();
        // Renaming a datum again replaces its older key.
        p.set_name("save", "app.ts#onSave=d2", &["app.ts#onSave=d".into()], Some("doc")).unwrap();
        let again = Project::open(&dir).unwrap();
        let n = &again.names["save"].0;
        assert_eq!(n.len(), 2);
        assert_eq!(n["app.ts#onSave=r"], "receipt");
        assert_eq!(n["app.ts#onSave=d2"], "doc");
        // A name the trace cannot hold is refused when read.
        std::fs::write(dir.join(NAMES), "[save]\n\"a#f=x\" = \"two words\"\n").unwrap();
        assert!(matches!(Project::open(&dir), Err(ProjectError::Config(_))));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_name_that_cannot_be_saved_is_not_kept() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, p) = project(case);
        let mut p = p.unwrap();
        p.set_name("save", "app.ts#onSave=r", &[], Some("receipt")).unwrap();
        let huge = "x".repeat(usize::try_from(MAX_CONFIG).unwrap());
        p.set_name("save", "app.ts#onSave=d", &["app.ts#onSave=r".into()], Some(&huge)).unwrap_err();
        assert_eq!(p.names["save"].0.len(), 1);
        assert_eq!(p.names["save"].0["app.ts#onSave=r"], "receipt");
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_taught_entry_is_appended_to_the_catalog_and_read() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        let entry = "# Taught at app.ts:3\n[[ignore]]\nmodule = \"clsx\"\nfunction = \"default\"\n";
        append_catalog(&dir, entry).unwrap();
        // The person's own text stays as it was, and the next entry goes after it.
        std::fs::write(dir.join(CATALOG), format!("# ours\n{}", std::fs::read_to_string(dir.join(CATALOG)).unwrap())).unwrap();
        let more = "# Taught at app.ts:9\n[[fluent]]\nmodule = \"m\"\nfunction = \"A.b\"\n";
        append_catalog(&dir, more).unwrap();
        let text = std::fs::read_to_string(dir.join(CATALOG)).unwrap();
        assert!(text.starts_with("version = 1\n") || text.starts_with("# ours\n"), "{text}");
        assert!(text.contains("# ours\n"), "{text}");
        assert!(text.ends_with(more), "{text}");
        let p = Project::open(&dir).unwrap();
        assert!(p.catalog.ignored("clsx", "default"));
        assert!(p.catalog.fluent("m", "A.b"));
        // An entry that would not read back is not written.
        append_catalog(&dir, "[[sink]]\nmodule = \"x\"\n").unwrap_err();
        assert_eq!(std::fs::read_to_string(dir.join(CATALOG)).unwrap(), text);
        drop(std::fs::remove_dir_all(dir));
    }

    const OURS: &str = "version = 1\n\n# Our own: the email client.\n[[sink]]\nmodule = \"mailer\"\nfunction = \"send\"\npayload = 0\nactor = \"Mail\"\n\n\
                        # Taught at a.ts:3\n[[ignore]]\nmodule = \"clsx\"\nfunction = \"default\"\n\n\
                        [[handler]]\nmodule = \"fastify\"\nfunction = \"FastifyInstance.get\"\nparams = [\"FastifyRequest\"]\n";

    #[cfg(unix)]
    #[test]
    fn a_linked_settings_folder_is_never_written_through() {
        let (dir, _) = project("");
        let outside = dir.with_extension("outside");
        drop(std::fs::remove_dir_all(&outside));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("catalog.toml"), OURS).unwrap();
        std::fs::remove_dir_all(dir.join(".flowmap")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join(".flowmap")).unwrap();
        let clsx = "[[ignore]]\nmodule = \"clsx\"\nfunction = \"default\"";
        remove_catalog_entry(&dir, "ignore", 0, clsx).unwrap_err();
        replace_catalog_entry(&dir, "ignore", 0, clsx, "[[ignore]]\nmodule = \"a\"\nfunction = \"b\"\n").unwrap_err();
        assert_eq!(std::fs::read_to_string(outside.join("catalog.toml")).unwrap(), OURS);
        drop(std::fs::remove_dir_all(dir));
        drop(std::fs::remove_dir_all(outside));
    }

    #[cfg(unix)]
    #[test]
    fn a_use_case_is_never_renamed_or_removed_through_a_linked_settings_folder() {
        let (dir, _) = project("");
        let outside = dir.with_extension("outside-cases");
        drop(std::fs::remove_dir_all(&outside));
        std::fs::create_dir_all(&outside).unwrap();
        let cases = "[a]\ntitle = \"A\"\nsource = \"src\"\nentry = \"app.ts#a\"\nactor = \"User\"\n";
        std::fs::write(outside.join("use-cases.toml"), cases).unwrap();
        std::fs::remove_dir_all(dir.join(".flowmap")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join(".flowmap")).unwrap();
        remove_use_case(&dir, "a").unwrap_err();
        rename_use_case(&dir, "a", "B").unwrap_err();
        assert_eq!(std::fs::read_to_string(outside.join("use-cases.toml")).unwrap(), cases);
        drop(std::fs::remove_dir_all(dir));
        drop(std::fs::remove_dir_all(outside));
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_settings_folder_is_never_read_through() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project("");
        let outside = dir.with_extension("outside-read");
        drop(std::fs::remove_dir_all(&outside));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("catalog.toml"), OURS).unwrap();
        std::fs::write(outside.join("use-cases.toml"), case).unwrap();
        std::fs::remove_dir_all(dir.join(".flowmap")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join(".flowmap")).unwrap();
        let Err(ProjectError::Config(why)) = catalog_of(&dir) else { panic!("a linked .flowmap is refused") };
        assert_eq!(why, ".flowmap: must be a plain folder");
        assert!(matches!(Project::open(&dir), Err(ProjectError::Config(_))));
        std::fs::remove_file(dir.join(".flowmap")).unwrap();
        std::fs::write(dir.join(".flowmap"), "").unwrap();
        assert!(matches!(catalog_of(&dir), Err(ProjectError::Config(_))), "a file named .flowmap is refused");
        std::fs::remove_file(dir.join(".flowmap")).unwrap();
        assert_eq!(catalog_of(&dir).unwrap(), flowmap_core::builtin_catalog(), "no .flowmap reads the built-ins");
        drop(std::fs::remove_dir_all(dir));
        drop(std::fs::remove_dir_all(outside));
    }

    #[test]
    fn the_project_catalog_is_listed_entry_by_entry() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        std::fs::write(dir.join(CATALOG), OURS).unwrap();
        let rows = catalog_rows(&dir).unwrap();
        let brief: Vec<(String, usize, String, String, bool)> =
            rows.iter().map(|r| (r.kind.clone(), r.index, r.module.clone(), r.function.clone(), r.teach.is_some())).collect();
        assert_eq!(
            brief,
            [
                ("sink".into(), 0, "mailer".into(), "send".into(), true),
                ("ignore".into(), 0, "clsx".into(), "default".into(), true),
                ("handler".into(), 0, "fastify".into(), "FastifyInstance.get".into(), false),
            ]
        );
        assert!(rows[0].text.contains("# Our own: the email client."), "{}", rows[0].text);
        assert!(rows.iter().all(|r| !r.builtin));
        assert!(builtin_rows().iter().all(|r| r.builtin) && builtin_rows().iter().any(|r| r.module == "fastify"));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn entries_in_an_inline_array_are_listed_first_and_can_be_removed_or_replaced() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        let inline = "sink = [{ module = \"mailer\", function = \"send\", payload = 0 }, { module = \"sms\", function = \"text\", payload = 0 }]\n\n[[ignore]]\nmodule = \"clsx\"\nfunction = \"default\"\n";
        std::fs::write(dir.join(CATALOG), inline).unwrap();
        let rows = catalog_rows(&dir).unwrap();
        let brief: Vec<(&str, usize, &str, bool)> =
            rows.iter().map(|r| (r.kind.as_str(), r.index, r.module.as_str(), r.teach.is_some())).collect();
        assert_eq!(brief, [("sink", 0, "mailer", true), ("sink", 1, "sms", true), ("ignore", 0, "clsx", true)]);
        remove_catalog_entry(&dir, "sink", 0, &rows[0].text).unwrap();
        let text = std::fs::read_to_string(dir.join(CATALOG)).unwrap();
        let catalog = Catalog::parse(&text).unwrap();
        assert!(!text.contains("mailer") && text.contains("sms") && catalog.ignored("clsx", "default"), "{text}");
        let rows = catalog_rows(&dir).unwrap();
        let good = "[[exchange]]\nmodule = \"sms\"\nfunction = \"text\"\nactor = \"Phone\"\n";
        replace_catalog_entry(&dir, "sink", 0, &rows[0].text, good).unwrap();
        let kinds: Vec<String> = catalog_rows(&dir).unwrap().into_iter().map(|r| r.kind).collect();
        assert_eq!(kinds, ["ignore", "exchange"]);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn an_entry_replaced_by_a_kind_written_inline_joins_that_kind() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        let inline = "exchange = [{ module = \"a\", function = \"b\", actor = \"A\" }]\n\n[[sink]]\nmodule = \"sms\"\nfunction = \"text\"\npayload = 0\n";
        std::fs::write(dir.join(CATALOG), inline).unwrap();
        let rows = catalog_rows(&dir).unwrap();
        let good = "[[exchange]]\nmodule = \"sms\"\nfunction = \"text\"\nactor = \"Phone\"\n";
        replace_catalog_entry(&dir, "sink", 0, &rows[1].text, good).unwrap();
        let brief: Vec<(String, String)> = catalog_rows(&dir).unwrap().into_iter().map(|r| (r.kind, r.module)).collect();
        assert_eq!(brief, [("exchange".to_owned(), "a".to_owned()), ("exchange".to_owned(), "sms".to_owned())]);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn an_entry_is_removed_with_its_comment_and_the_rest_kept_as_written() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        std::fs::write(dir.join(CATALOG), OURS).unwrap();
        let rows = catalog_rows(&dir).unwrap();
        let clsx = &rows[1].text;
        // The file changed since it was listed: nothing is removed.
        let wrong = clsx.replace("default", "other");
        remove_catalog_entry(&dir, "ignore", 0, &wrong).unwrap_err();
        remove_catalog_entry(&dir, "ignore", 0, clsx).unwrap();
        let text = std::fs::read_to_string(dir.join(CATALOG)).unwrap();
        assert!(!text.contains("clsx") && !text.contains("Taught at a.ts:3"), "{text}");
        assert!(text.contains("# Our own: the email client.\n[[sink]]"), "{text}");
        assert!(text.contains("[[handler]]"), "{text}");
        assert!(!Project::open(&dir).unwrap().catalog.ignored("clsx", "default"));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn entry_points_are_rows_named_by_their_call_files_or_props_and_can_be_removed() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        let text = "[[entry_point]]\nform = \"call\"\nmodule = \"@acme/jobs\"\nfunction = \"registerJob\"\nhandler = 1\nactor = \"Queue\"\n\n\
                    [[entry_point]]\nform = \"file\"\nfiles = \"pages/**/*.ts\"\nexports = [\"default\"]\nactor = \"Client\"\n\n\
                    [[entry_point]]\nform = \"jsx\"\nprops = \"on*\"\nactor = \"User\"\n";
        std::fs::write(dir.join(CATALOG), text).unwrap();
        let rows = catalog_rows(&dir).unwrap();
        let brief: Vec<(usize, &str, &str, bool)> =
            rows.iter().map(|r| (r.index, r.module.as_str(), r.function.as_str(), r.teach.is_some())).collect();
        assert_eq!(brief, [(0, "@acme/jobs", "registerJob", true), (1, "", "pages/**/*.ts", false), (2, "", "on*", false)]);
        remove_catalog_entry(&dir, "entry_point", 2, &rows[2].text).unwrap();
        remove_catalog_entry(&dir, "entry_point", 1, &rows[1].text).unwrap();
        let left = std::fs::read_to_string(dir.join(CATALOG)).unwrap();
        assert!(left.contains("registerJob") && !left.contains("pages/") && !left.contains("on*"), "{left}");
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn an_entry_without_a_module_or_function_is_removed_by_its_text() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        std::fs::write(dir.join(CATALOG), "[[mutator]]\nmethods = [\"draw\"]\n").unwrap();
        let rows = catalog_rows(&dir).unwrap();
        assert_eq!((rows[0].module.as_str(), rows[0].function.as_str()), ("", ""));
        remove_catalog_entry(&dir, "mutator", 0, &rows[0].text).unwrap();
        assert!(catalog_rows(&dir).unwrap().is_empty());
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_catalog_is_read_in_a_folder_with_no_use_cases_yet() {
        let (dir, _) = project("");
        std::fs::remove_file(dir.join(CONFIG)).unwrap();
        assert!(matches!(Project::open(&dir), Err(ProjectError::NoConfig)));
        std::fs::write(dir.join(CATALOG), OURS).unwrap();
        let catalog = catalog_of(&dir).unwrap();
        assert!(catalog.ignored("clsx", "default"));
        assert!(catalog.handler("fastify", "FastifyInstance.get").is_some());
        std::fs::write(dir.join(CATALOG), "[[sink]]\nmodule = \"mailer\"\nfunction = \"send\"\n").unwrap();
        let Err(ProjectError::Config(why)) = catalog_of(&dir) else { panic!("a catalog that does not parse is an error") };
        assert!(why.starts_with(".flowmap/catalog.toml: "), "{why}");
        std::fs::remove_file(dir.join(CATALOG)).unwrap();
        assert_eq!(catalog_of(&dir).unwrap(), flowmap_core::builtin_catalog());
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_catalog_that_does_not_read_as_one_is_not_listed() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        for bad in ["version = 2\n", "[[sink]]\nmodule = \"mailer\"\nfunction = \"send\"\n"] {
            std::fs::write(dir.join(CATALOG), bad).unwrap();
            assert!(catalog_rows(&dir).is_err(), "{bad}");
        }
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn an_entry_written_ahead_of_the_one_listed_is_not_removed_in_its_place() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        std::fs::write(dir.join(CATALOG), "[[mutator]]\nmethods = [\"draw\"]\n\n[[mutator]]\nmethods = [\"fill\"]\n").unwrap();
        let listed = catalog_rows(&dir).unwrap();
        let ahead = "[[mutator]]\nmethods = [\"stroke\"]\n\n[[mutator]]\nmethods = [\"draw\"]\n\n[[mutator]]\nmethods = [\"fill\"]\n";
        std::fs::write(dir.join(CATALOG), ahead).unwrap();
        remove_catalog_entry(&dir, "mutator", 0, &listed[0].text).unwrap_err();
        replace_catalog_entry(&dir, "mutator", 0, &listed[0].text, "[[ignore]]\nmodule = \"a\"\nfunction = \"b\"\n").unwrap_err();
        assert_eq!(std::fs::read_to_string(dir.join(CATALOG)).unwrap(), ahead);
        remove_catalog_entry(&dir, "mutator", 1, &listed[0].text).unwrap();
        assert!(!std::fs::read_to_string(dir.join(CATALOG)).unwrap().contains("draw"));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn an_edit_replaces_the_entry_in_one_write_or_not_at_all() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        std::fs::write(dir.join(CATALOG), OURS).unwrap();
        let listed = catalog_rows(&dir).unwrap();
        let mailer = &listed[0].text;
        let bad = "[[sink]]\nmodule = \"mailer\"\n";
        replace_catalog_entry(&dir, "sink", 0, mailer, bad).unwrap_err();
        assert_eq!(std::fs::read_to_string(dir.join(CATALOG)).unwrap(), OURS);
        let good = "# Taught at a.ts:9\n[[exchange]]\nmodule = \"mailer\"\nfunction = \"send\"\nactor = \"Mail\"\n";
        replace_catalog_entry(&dir, "sink", 0, mailer, good).unwrap();
        let rows = catalog_rows(&dir).unwrap();
        let kinds: Vec<&str> = rows.iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(kinds, ["ignore", "handler", "exchange"]);
        let text = std::fs::read_to_string(dir.join(CATALOG)).unwrap();
        assert!(!text.contains("Our own") && text.contains("# Taught at a.ts:9\n[[exchange]]"), "{text}");
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn an_append_that_would_pass_the_size_cap_writes_nothing() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, _) = project(case);
        let pad = usize::try_from(MAX_CONFIG).unwrap() - 64;
        let text = format!("version = 1\n#{}\n", "x".repeat(pad));
        std::fs::write(dir.join(CATALOG), &text).unwrap();
        let entry = "# Taught at app.ts:3\n[[ignore]]\nmodule = \"clsx\"\nfunction = \"default\"\n";
        let e = append_catalog(&dir, entry).unwrap_err();
        assert!(e.to_string().contains("256 KB"), "{e}");
        assert_eq!(std::fs::read_to_string(dir.join(CATALOG)).unwrap(), text);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn config_files_are_the_toml_files_directly_in_flowmap() {
        let root = Path::new("/p");
        assert!(is_config(root, Path::new("/p/.flowmap/catalog.toml")));
        assert!(is_config(root, Path::new("/p/.flowmap/use-cases.toml")));
        assert!(!is_config(root, Path::new("/p/.flowmap/.catalog.toml.flowmap-7")), "the temp file of an atomic write");
        assert!(!is_config(root, Path::new("/p/.flowmap/notes.md")));
        assert!(!is_config(root, Path::new("/p/.flowmap/sub/catalog.toml")));
        assert!(!is_config(root, Path::new("/p/src/catalog.toml")));
        assert!(!is_config(root, Path::new("/q/.flowmap/catalog.toml")));
    }

    #[test]
    fn a_reread_project_says_whether_its_settings_changed() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, p) = project(case);
        let p = p.unwrap();
        assert!(p.same_settings(&Project::open(&dir).unwrap()));
        std::fs::write(dir.join(CATALOG), "[[ignore]]\nmodule = \"clsx\"\nfunction = \"default\"\n").unwrap();
        assert!(!p.same_settings(&Project::open(&dir).unwrap()));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_group_is_added_edited_and_removed_in_groups_toml() {
        let (dir, _) = project("");
        std::fs::remove_dir_all(dir.join(".flowmap")).unwrap();
        let members = ["data".to_owned(), "cache".to_owned()];
        let g = GroupText { name: " Persistence ", note: Some("Where drafts go"), parent: "src/", members: &members };
        append_group(&dir, &g).unwrap();
        let text = std::fs::read_to_string(dir.join(GROUPS)).unwrap();
        assert!(text.starts_with("version = 1\n"), "{text}");
        let keys: Vec<&str> = text.lines().filter_map(|l| l.split_once(" = ").map(|(k, _)| k)).collect();
        assert_eq!(keys, ["version", "members", "name", "note", "parent"], "{text}");
        // A comment above a group stays with it when it is edited, and goes with it when it is removed.
        std::fs::write(
            dir.join(GROUPS),
            format!("{text}\n# Kept by hand\n[[group]]\nmembers = [\"ui\"]\nname = \"Screens\"\nparent = \"src/\"\n"),
        )
        .unwrap();
        let other = ["ui".to_owned(), "app.ts".to_owned()];
        let edited = GroupText { name: "Front", note: None, parent: "src/", members: &other };
        replace_group(&dir, &GroupAt { index: 1, name: "Screens", parent: "src/" }, &edited).unwrap();
        let text = std::fs::read_to_string(dir.join(GROUPS)).unwrap();
        assert!(text.contains("# Kept by hand\n[[group]]\nmembers = [\"ui\", \"app.ts\"]\nname = \"Front\""), "{text}");
        let g = Groups::parse(&text).unwrap();
        assert_eq!(
            g.list().iter().map(|g| (g.name.as_str(), g.note.as_deref())).collect::<Vec<_>>(),
            [("Persistence", Some("Where drafts go")), ("Front", None)]
        );
        // Changed since it was read: nothing is written.
        let stale = replace_group(&dir, &GroupAt { index: 1, name: "Screens", parent: "src/" }, &edited);
        assert!(stale.unwrap_err().to_string().contains("changed since"));
        drop(remove_group(&dir, &GroupAt { index: 5, name: "Front", parent: "src/" }).unwrap_err());
        // A second group of the same parent with the same name does not read: nothing is written.
        let twin = GroupText { name: "persistence", note: None, parent: "src", members: &other };
        assert!(append_group(&dir, &twin).unwrap_err().to_string().contains("same name"));
        assert_eq!(std::fs::read_to_string(dir.join(GROUPS)).unwrap(), text);
        remove_group(&dir, &GroupAt { index: 1, name: "Front", parent: "src" }).unwrap();
        let text = std::fs::read_to_string(dir.join(GROUPS)).unwrap();
        assert!(!text.contains("Kept by hand") && !text.contains("Front"), "{text}");
        remove_group(&dir, &GroupAt { index: 0, name: "Persistence", parent: "src/" }).unwrap();
        assert_eq!(Groups::parse(&std::fs::read_to_string(dir.join(GROUPS)).unwrap()).unwrap(), Groups::default());
        drop(remove_group(&dir, &GroupAt { index: 0, name: "Persistence", parent: "src/" }).unwrap_err());
        drop(std::fs::remove_dir_all(dir));
    }

    #[cfg(unix)]
    #[test]
    fn a_group_is_not_written_through_a_linked_flowmap_folder() {
        let (dir, _) = project("");
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::remove_dir_all(dir.join(".flowmap")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.join(".flowmap")).unwrap();
        let members = ["data".to_owned()];
        let g = GroupText { name: "A", note: None, parent: ".", members: &members };
        drop(append_group(&dir, &g).unwrap_err());
        assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none());
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn groups_are_read_their_problems_listed_and_a_change_is_a_settings_change() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, p) = project(case);
        let p = p.unwrap();
        assert!(p.groups.is_empty());
        for d in ["src/data", "src/cache", "src/ui"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(
            dir.join(GROUPS),
            "[[group]]\nname = \"Persistence\"\nparent = \"src/\"\nmembers = [\"data\", \"cache\", \"gone\"]\n\
             [[group]]\nname = \"Elsewhere\"\nparent = \"nowhere/\"\nmembers = [\"x\"]\n",
        )
        .unwrap();
        let q = Project::open(&dir).unwrap();
        assert!(!p.same_settings(&q));
        assert!(p.analyzes_alike(&q), "groups change no analysis");
        assert_eq!(q.groups.for_source("src").list().first().map(|g| g.id.as_str()), Some("group:.|persistence"));
        let problems: Vec<String> = q.group_problems().into_iter().map(|p| format!("{}: {}", p.group, p.problem)).collect();
        assert_eq!(
            problems,
            ["Persistence: `gone` matches nothing in `src/`", "Elsewhere: its parent `nowhere/` is not a folder of the project"]
        );
        // A file that does not read keeps the project from opening, as a broken catalog does: the app keeps the old settings.
        std::fs::write(dir.join(GROUPS), "[[group]]\nname = \"\"\nparent = \".\"\nmembers = [\"a\"]\n").unwrap();
        assert!(Project::open(&dir).is_err_and(|e| e.to_string().starts_with(GROUPS)));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_version_key_is_read_and_a_newer_one_refused() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, p) = project(&format!("version = 1\n{case}"));
        assert_eq!(p.unwrap().cases.len(), 1);
        drop(std::fs::remove_dir_all(dir));
        let (dir, p) = project(&format!("version = 2\n{case}"));
        assert!(matches!(p, Err(ProjectError::Config(e)) if e.contains("newer")));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn this_repositorys_use_cases_call_nothing_the_catalog_does_not_cover() {
        // Flowmap's own `.flowmap/`, read as the app reads a project and walked as `flowmap unknown` walks it.
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let p = Project::open(&root).unwrap();
        let ids: Vec<&str> = p.cases.keys().map(String::as_str).collect();
        assert_eq!(
            ids,
            ["flowmap", "flowmap-app", "open-folder"],
            "a use case was added to or removed from .flowmap/use-cases.toml: list it here"
        );
        let mut opts = flowmap_core::Options::new(flowmap_core::Tier::One, flowmap_core::Level::Function);
        opts.catalog = p.catalog.clone();
        for (id, case) in &p.cases {
            let model = flowmap_core::analyze_model(&p.inside(&case.source).unwrap(), &case.entry, &opts).unwrap();
            // A file that does not parse hides its calls.
            assert!(model.diagnostics.broken.is_empty(), "{id}: {:?}", model.diagnostics.broken);
            let unknown: Vec<String> = model
                .unknown_calls()
                .iter()
                .map(|u| format!("{} {}", u.site, u.keys.first().map_or_else(String::new, |k| format!("{} {}", k.module, k.function))))
                .collect();
            assert!(unknown.is_empty(), "{id} calls what no catalog entry covers (add an entry to .flowmap/catalog.toml): {unknown:#?}");
        }
    }
}
