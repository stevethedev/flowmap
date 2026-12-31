//! Logical groups (spec: Rule 10.6; design: Groups): some of a folder's children, named as one box.
//!
//! A person writes them in `.flowmap/groups.toml`. A group sits between its parent and the children it matches,
//! so the boxes stay a tree and every closed box is still folded from the function-level trace.
//!
//! ```toml
//! version = 1
//!
//! [[group]]
//! members = ["flowmap-lang-*"]
//! name = "Languages"
//! note = "One frontend per language"
//! parent = "crates/"
//! ```
//!
//! Groups are claims, not facts from the code: [`Groups::check`] lists what no longer holds and nothing is fixed.

use crate::catalog::glob;
use serde::{Deserialize, Serialize};

/// The `groups.toml` format this Flowmap reads.
const FORMAT: i64 = 1;
/// The longest name a group may have, in characters.
const MAX_NAME: usize = 64;
/// At most this many groups and patterns in a group: the file is untrusted text.
const MAX_GROUPS: usize = 500;
const MAX_MEMBERS: usize = 100;

/// One group, its parent written as a box id of the analyzed folder: `.` or `a/b/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// `group:<parent>|<slug>`.
    pub id: String,
    pub name: String,
    pub parent: String,
    /// Globs matched against a child's own name: `flowmap-lang-*`, `*.ts`.
    pub members: Vec<String>,
    pub note: Option<String>,
    /// Its place among the file's `[[group]]` tables, for writing it again (design: Groups, making them in the app).
    pub index: usize,
}

impl Group {
    /// Whether the child named `name` (a folder's name without its `/`, or a file's) is one of this group's.
    #[must_use]
    pub fn holds(&self, name: &str) -> bool {
        self.pattern_holding(name).is_some()
    }

    /// The first member, as written, that matches the child named `name`.
    #[must_use]
    pub fn pattern_holding(&self, name: &str) -> Option<&str> {
        self.members.iter().map(String::as_str).find(|m| glob(m, name).is_some())
    }
}

/// The project's groups, in the order written: a child two groups match is the first's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Groups(Vec<Group>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    version: Option<i64>,
    #[serde(default)]
    group: Vec<Raw>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    name: String,
    parent: String,
    members: Vec<String>,
    #[serde(default)]
    note: Option<String>,
}

/// What no longer holds of a group (design: Groups, "flagged, never fixed").
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct GroupProblem {
    /// The group's name, as written.
    pub group: String,
    pub problem: String,
}

/// A group's slug: its name in lowercase, every run of other characters one `-`.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// A child's own name: `b` for `a/b/`, `c.ts` for `a/c.ts`.
#[must_use]
pub fn own_name(id: &str) -> &str {
    id.trim_end_matches('/').rsplit('/').next().unwrap_or(id)
}

/// Whether `p` can be a group's parent: `.`, or a folder id without `.`/`..` parts, `#`, `|` or a box prefix.
fn is_folder(p: &str) -> bool {
    p == "."
        || (p.ends_with('/')
            && !p.starts_with('/')
            && !p.contains(['#', '|', '\\'])
            && !p.starts_with("actor:")
            && !p.starts_with("store:")
            && !p.starts_with("group:")
            && !p.starts_with("case:")
            && p.trim_end_matches('/').split('/').all(|s| !s.is_empty() && s != "." && s != ".."))
}

impl Groups {
    /// Reads `groups.toml`. Group parents are folders of the project, from its root.
    ///
    /// # Errors
    ///
    /// The file is not TOML of this shape, is a newer version, or a group's name, parent or members do not
    /// read: an empty or overlong name, a name with control characters or no letter or digit, two groups of
    /// one parent with one slug, a parent that is not `.` or a folder, a member with a `/` or none at all.
    pub fn parse(text: &str) -> Result<Self, String> {
        let file: File = toml::from_str(text).map_err(|e| e.to_string())?;
        match file.version {
            None | Some(FORMAT) => {}
            Some(v) if v > FORMAT => return Err(format!("version {v} is newer than this Flowmap reads ({FORMAT}); update Flowmap")),
            Some(v) => return Err(format!("version must be {FORMAT}, not {v}")),
        }
        if file.group.len() > MAX_GROUPS {
            return Err(format!("more than {MAX_GROUPS} groups"));
        }
        let mut out: Vec<Group> = Vec::new();
        for (index, r) in file.group.into_iter().enumerate() {
            let name = r.name.trim().to_owned();
            let bad = |why: &str| Err(format!("group `{}`: {why}", name.chars().filter(|c| !c.is_control()).collect::<String>()));
            if name.is_empty() || name.chars().count() > MAX_NAME {
                return bad(&format!("a name is 1 to {MAX_NAME} characters"));
            }
            if name.chars().any(char::is_control) {
                return bad("a name has no control characters");
            }
            let s = slug(&name);
            if s.is_empty() {
                return bad("a name needs a letter or digit");
            }
            let parent = if r.parent == "." || r.parent.ends_with('/') { r.parent } else { format!("{}/", r.parent) };
            if !is_folder(&parent) {
                return bad("its parent is `.` or a folder inside the project, such as `crates/`");
            }
            if r.members.is_empty() || r.members.len() > MAX_MEMBERS {
                return bad(&format!("it has 1 to {MAX_MEMBERS} members"));
            }
            if r.members.iter().any(|m| m.is_empty() || m.contains(['/', '\\']) || m.chars().any(char::is_control)) {
                return bad("a member is a name or a pattern of one name, without `/`");
            }
            if r.note.as_deref().is_some_and(|n| n.chars().any(|c| c.is_control() && c != '\n')) {
                return bad("a note has no control characters but line breaks");
            }
            let id = format!("group:{parent}|{s}");
            if out.iter().any(|g| g.id == id) {
                return bad("another group of the same parent has the same name");
            }
            out.push(Group { id, name, parent, members: r.members, note: r.note, index });
        }
        Ok(Self(out))
    }

    /// The parent a group of box `parent` (a box id of a use case analyzing `source`: `.` or a folder) is written
    /// with in `groups.toml`, from the project's root: the inverse of `for_source`'s rebasing.
    #[must_use]
    pub fn project_parent(source: &str, parent: &str) -> String {
        let src = source.trim_matches('/').trim_start_matches("./");
        match (src, parent) {
            ("" | ".", p) => p.to_owned(),
            (s, ".") => format!("{s}/"),
            (s, p) => format!("{s}/{p}"),
        }
    }

    /// The groups as seen from a use case analyzing `source` (a folder of the project, `.` for its root): parents
    /// rebased to box ids of that folder. Groups whose parent is outside it, or is the folder's own parent or
    /// above, are left out.
    #[must_use]
    pub fn for_source(&self, source: &str) -> Self {
        let src = source.trim_matches('/');
        let src = if src.is_empty() || src == "." { String::new() } else { format!("{}/", src.trim_start_matches("./")) };
        let rebased = self.0.iter().filter_map(|g| {
            let rel = if g.parent == "." { "" } else { g.parent.as_str() };
            let parent = match rel.strip_prefix(src.as_str())? {
                "" => ".".to_owned(),
                p => p.to_owned(),
            };
            Some(Group { id: format!("group:{parent}|{}", slug(&g.name)), parent, ..g.clone() })
        });
        Self(rebased.collect())
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[must_use]
    pub fn list(&self) -> &[Group] {
        &self.0
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Group> {
        self.0.iter().find(|g| g.id == id)
    }

    /// The group holding `child`, a folder or file directly inside `parent`: the first that matches it.
    #[must_use]
    pub fn holder(&self, parent: &str, child: &str) -> Option<&Group> {
        if child.contains('#') || child.contains(':') {
            return None;
        }
        let name = own_name(child);
        self.0.iter().find(|g| g.parent == parent && g.holds(name))
    }

    /// What no longer holds, with `children(folder)` the names inside a folder of the project (`.` its root), or
    /// `None` when there is no such folder: a missing parent, a member pattern that matches nothing, a group that
    /// holds nothing, and a child another group already holds.
    #[must_use]
    pub fn check(&self, children: &dyn Fn(&str) -> Option<Vec<String>>) -> Vec<GroupProblem> {
        let mut out = Vec::new();
        let problem = |g: &Group, text: String| GroupProblem { group: g.name.clone(), problem: text };
        for (i, g) in self.0.iter().enumerate() {
            let Some(names) = children(&g.parent) else {
                out.push(problem(g, format!("its parent `{}` is not a folder of the project", g.parent)));
                continue;
            };
            for m in &g.members {
                if !names.iter().any(|n| glob(m, n).is_some()) {
                    out.push(problem(g, format!("`{m}` matches nothing in `{}`", g.parent)));
                }
            }
            let mut held = 0;
            for n in names.iter().filter(|n| g.holds(n)) {
                match self.0.iter().take(i).find(|o| o.parent == g.parent && o.holds(n)) {
                    Some(first) => out.push(problem(g, format!("`{n}` is also in `{}`, which keeps it", first.name))),
                    None => held += 1,
                }
            }
            if held == 0 && g.members.iter().any(|m| names.iter().any(|n| glob(m, n).is_some())) {
                out.push(problem(g, "holds nothing: every child it matches is in an earlier group".into()));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"
version = 1

[[group]]
members = ["flowmap-lang-*"]
name = "Languages"
note = "One frontend per language"
parent = "crates/"

[[group]]
members = ["flowmap-cli", "flowmap-app"]
name = "Front ends & shells"
parent = "crates"
"#;

    #[test]
    fn groups_are_read_with_ids_from_their_parent_and_slug() {
        let g = Groups::parse(TEXT).unwrap();
        let ids: Vec<&str> = g.list().iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["group:crates/|languages", "group:crates/|front-ends-shells"]);
        assert_eq!(g.holder("crates/", "crates/flowmap-lang-ts/").map(|g| g.name.as_str()), Some("Languages"));
        assert_eq!(g.holder("crates/", "crates/flowmap-cli/").map(|g| g.name.as_str()), Some("Front ends & shells"));
        assert_eq!(g.holder("crates/", "crates/flowmap-model/"), None);
        assert_eq!(g.holder(".", "crates/"), None);
        assert_eq!(g.holder("crates/", "crates/flowmap-cli/x.rs#f"), None);
    }

    #[test]
    fn a_group_that_does_not_read_is_refused() {
        let one = |body: &str| Groups::parse(&format!("[[group]]\n{body}"));
        drop(one("name = \"\"\nparent = \".\"\nmembers = [\"a\"]").unwrap_err());
        drop(one("name = \"---\"\nparent = \".\"\nmembers = [\"a\"]").unwrap_err());
        drop(one("name = \"A\"\nparent = \"../x/\"\nmembers = [\"a\"]").unwrap_err());
        drop(one("name = \"A\"\nparent = \"/etc/\"\nmembers = [\"a\"]").unwrap_err());
        drop(one("name = \"A\"\nparent = \"a#b/\"\nmembers = [\"a\"]").unwrap_err());
        drop(one("name = \"A\"\nparent = \".\"\nmembers = []").unwrap_err());
        drop(one("name = \"A\"\nparent = \".\"\nmembers = [\"a/b\"]").unwrap_err());
        drop(one("name = \"A\\u0007\"\nparent = \".\"\nmembers = [\"a\"]").unwrap_err());
        drop(one("name = \"A\"\nparent = \".\"\nmembers = [\"a\"]\nextra = 1").unwrap_err());
        drop(one(&format!("name = \"{}\"\nparent = \".\"\nmembers = [\"a\"]", "x".repeat(65))).unwrap_err());
        assert!(Groups::parse("version = 2").unwrap_err().contains("update Flowmap"));
        let twice =
            "[[group]]\nname = \"A\"\nparent = \".\"\nmembers = [\"a\"]\n[[group]]\nname = \"a\"\nparent = \".\"\nmembers = [\"b\"]";
        assert!(Groups::parse(twice).unwrap_err().contains("same name"));
        assert_eq!(Groups::parse("").unwrap(), Groups::default());
    }

    #[test]
    fn groups_are_rebased_to_a_use_cases_folder() {
        let g = Groups::parse(TEXT).unwrap();
        assert_eq!(g.for_source("."), g);
        let crates = g.for_source("crates");
        assert_eq!(crates.list().first().map(|g| (g.id.as_str(), g.parent.as_str())), Some(("group:.|languages", ".")));
        // Inside one crate, the groups of `crates/` are above the system: none apply.
        assert!(g.for_source("crates/flowmap-cli").is_empty());
        let top = Groups::parse("[[group]]\nname = \"A\"\nparent = \".\"\nmembers = [\"a\"]").unwrap();
        assert!(top.for_source("sub").is_empty());
    }

    #[test]
    fn a_box_parent_is_written_from_the_projects_root() {
        assert_eq!(Groups::project_parent(".", "."), ".");
        assert_eq!(Groups::project_parent(".", "crates/"), "crates/");
        assert_eq!(Groups::project_parent("src", "."), "src/");
        assert_eq!(Groups::project_parent("./src/", "data/"), "src/data/");
        // Rebasing what it writes gives the box back.
        let g = Groups::parse("[[group]]\nname = \"A\"\nparent = \"src/data/\"\nmembers = [\"a\"]").unwrap();
        assert_eq!(g.for_source("src").list().first().map(|g| g.parent.as_str()), Some("data/"));
        assert_eq!(own_name("src/data/"), "data");
        assert_eq!(own_name("src/app.ts"), "app.ts");
    }

    #[test]
    fn each_group_knows_its_place_in_the_file() {
        let g = Groups::parse(TEXT).unwrap();
        let places: Vec<usize> = g.list().iter().map(|g| g.index).collect();
        assert_eq!(places, (0..places.len()).collect::<Vec<_>>());
        // Rebasing leaves some out but keeps each one's place.
        let two = Groups::parse(
            "[[group]]\nname = \"A\"\nparent = \"x/\"\nmembers = [\"a\"]\n[[group]]\nname = \"B\"\nparent = \"y/\"\nmembers = [\"b\"]",
        )
        .unwrap();
        assert_eq!(two.for_source("y").list().first().map(|g| g.index), Some(1));
    }

    #[test]
    fn what_no_longer_holds_is_reported() {
        let g = Groups::parse(
            "[[group]]\nname = \"A\"\nparent = \"x/\"\nmembers = [\"a*\", \"gone\"]\n\
             [[group]]\nname = \"B\"\nparent = \"x/\"\nmembers = [\"ab\"]\n\
             [[group]]\nname = \"C\"\nparent = \"nowhere/\"\nmembers = [\"c\"]",
        )
        .unwrap();
        let list = |f: &str| (f == "x/").then(|| vec!["ab".to_owned(), "ac".to_owned(), "z".to_owned()]);
        let p: Vec<(String, String)> = g.check(&list).into_iter().map(|p| (p.group, p.problem)).collect();
        assert_eq!(
            p,
            [
                ("A".to_owned(), "`gone` matches nothing in `x/`".to_owned()),
                ("B".to_owned(), "`ab` is also in `A`, which keeps it".to_owned()),
                ("B".to_owned(), "holds nothing: every child it matches is in an earlier group".to_owned()),
                ("C".to_owned(), "its parent `nowhere/` is not a folder of the project".to_owned()),
            ]
        );
    }
}
