//! Making groups in the app (design: Groups): what the group panel lists for a parent box, and what a save of it
//! writes to `.flowmap/groups.toml`. The webview sends box ids; the names and the parent written come from the tree.

use crate::Res;
use crate::project::{GroupAt, GroupText};
use flowmap_core::groups::{Group, Groups, own_name};
use flowmap_core::view::{BoxKind, Tree};
use serde::{Deserialize, Serialize};

/// A box a group of its parent could hold, as the group panel lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
pub(crate) struct DraftChild {
    pub id: String,
    pub label: String,
    pub kind: BoxKind,
    /// The name of another group that holds it: it cannot be ticked.
    pub held_by: Option<String>,
    /// The member pattern of the group being edited that holds it, when that is not its own name.
    pub by_pattern: Option<String>,
}

/// The group being edited, as written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
pub(crate) struct DraftGroup {
    pub id: String,
    pub name: String,
    pub note: Option<String>,
    /// Members that are not the own name of a box listed: patterns, and names this use case does not reach.
    pub kept: Vec<String>,
}

/// What the group panel shows for a parent box (the system or a folder): its children, and the group edited.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
pub(crate) struct GroupDraft {
    pub parent: String,
    pub label: String,
    pub children: Vec<DraftChild>,
    /// The ids of the children the edited group holds by their own name.
    pub ticked: Vec<String>,
    pub group: Option<DraftGroup>,
}

/// A save of the group panel: box ids, and the edited group's kept members.
#[derive(Clone, Debug, Deserialize, ts_rs::TS)]
pub(crate) struct GroupEdit {
    pub parent: String,
    /// The group edited; none for a new one.
    pub group: Option<String>,
    pub name: String,
    pub note: Option<String>,
    /// Child box ids.
    pub members: Vec<String>,
    /// Members of the edited group kept as written.
    pub kept: Vec<String>,
}

/// The parent box, if a group can be made in it: the system or a folder of the tree.
fn parent_of<'t>(tree: &'t Tree, parent: &str) -> Res<&'t flowmap_core::view::TreeNode> {
    tree.nodes
        .get(parent)
        .filter(|n| matches!(n.kind, BoxKind::System | BoxKind::Folder))
        .ok_or_else(|| "groups are made in the system or a folder".to_owned())
}

/// The folders and files directly in `parent`, groups looked through, by id.
fn children_of(tree: &Tree, parent: &str) -> Res<Vec<String>> {
    let mut out = Vec::new();
    for c in &parent_of(tree, parent)?.children {
        match tree.nodes.get(c) {
            Some(n) if n.kind == BoxKind::Group => out.extend(n.children.iter().cloned()),
            Some(n) if matches!(n.kind, BoxKind::Folder | BoxKind::File) => out.push(c.clone()),
            _ => {}
        }
    }
    out.sort();
    Ok(out)
}

/// The group `id` of `parent`, as the tree has it.
fn group_of<'t>(tree: &'t Tree, parent: &str, id: &str) -> Res<&'t Group> {
    tree.groups().get(id).filter(|g| g.parent == parent).ok_or_else(|| "that group is no longer there; look again".to_owned())
}

/// What the group panel lists for `parent`, editing `group` when one is named.
pub(crate) fn draft(tree: &Tree, parent: &str, group: Option<&str>) -> Res<GroupDraft> {
    let label = parent_of(tree, parent)?.label.clone();
    let editing = group.map(|id| group_of(tree, parent, id)).transpose()?;
    let ids = children_of(tree, parent)?;
    let mut children = Vec::new();
    let mut ticked = Vec::new();
    for id in &ids {
        let Some(n) = tree.nodes.get(id) else { continue };
        let name = own_name(id);
        let holder = tree.groups().holder(parent, id);
        let mine = holder.zip(editing).is_some_and(|(h, e)| h.id == e.id);
        let by_pattern = if mine { editing.and_then(|e| e.pattern_holding(name)).filter(|p| *p != name) } else { None };
        if mine && by_pattern.is_none() {
            ticked.push(id.clone());
        }
        children.push(DraftChild {
            id: id.clone(),
            label: n.label.clone(),
            kind: n.kind,
            held_by: holder.filter(|_| !mine).map(|h| h.name.clone()),
            by_pattern: by_pattern.map(str::to_owned),
        });
    }
    let names: Vec<&str> = ids.iter().map(|id| own_name(id)).collect();
    let group = editing.map(|g| DraftGroup {
        id: g.id.clone(),
        name: g.name.clone(),
        note: g.note.clone(),
        kept: g.members.iter().filter(|m| !names.contains(&m.as_str())).cloned().collect(),
    });
    Ok(GroupDraft { parent: parent.to_owned(), label, children, ticked, group })
}

/// What a save writes: the group's members and parent as `groups.toml` has them, and the group it replaces.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Written {
    pub parent: String,
    pub members: Vec<String>,
    /// The edited group's place, name and parent in the file.
    pub at: Option<(usize, String, String)>,
}

impl Written {
    pub(crate) fn text<'a>(&'a self, edit: &'a GroupEdit) -> GroupText<'a> {
        GroupText { name: &edit.name, note: edit.note.as_deref(), parent: &self.parent, members: &self.members }
    }

    pub(crate) fn at(&self) -> Option<GroupAt<'_>> {
        self.at.as_ref().map(|(index, name, parent)| GroupAt { index: *index, name, parent })
    }
}

/// Checks a save against the tree of the use case analyzing `source`: each member a child of the parent that no
/// other group holds, each kept member one the edited group has. Members are written by their own names.
pub(crate) fn written(tree: &Tree, source: &str, edit: &GroupEdit) -> Res<Written> {
    let children = children_of(tree, &edit.parent)?;
    let editing = edit.group.as_deref().map(|id| group_of(tree, &edit.parent, id)).transpose()?;
    let mut members: Vec<String> = Vec::new();
    for m in &edit.kept {
        if !editing.is_some_and(|g| g.members.contains(m)) {
            return Err(format!("`{m}` is not a member of this group"));
        }
        if !members.contains(m) {
            members.push(m.clone());
        }
    }
    for id in &edit.members {
        if !children.contains(id) {
            return Err(format!("{} is not in {}", own_name(id), parent_of(tree, &edit.parent)?.label));
        }
        if let Some(h) = tree.groups().holder(&edit.parent, id).filter(|h| editing.is_none_or(|e| e.id != h.id)) {
            return Err(format!("{} is already in {}", own_name(id), h.name));
        }
        let name = own_name(id).to_owned();
        if !members.contains(&name) {
            members.push(name);
        }
    }
    if members.is_empty() {
        return Err("a group holds at least one box".to_owned());
    }
    let parent = Groups::project_parent(source, &edit.parent);
    let at = editing.map(|g| (g.index, g.name.clone(), Groups::project_parent(source, &g.parent)));
    Ok(Written { parent, members, at })
}

/// The edited group's place, name and parent in the file, for a removal.
pub(crate) fn removed(tree: &Tree, source: &str, group: &str) -> Res<(usize, String, String)> {
    let g = tree.groups().get(group).ok_or_else(|| "that group is no longer there; look again".to_owned())?;
    Ok((g.index, g.name.clone(), Groups::project_parent(source, &g.parent)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowmap_core::trace::Trace;

    fn tree(groups: &str) -> Tree {
        let trace = Trace::parse(
            "actor Host : entry app.ts#onSave\n\
             exchange actor:Host -> app.ts#onSave : {draft} -> ∅\n\
             exchange app.ts#onSave -> ui/form.ts#title : {draft} -> {title}\n\
             exchange app.ts#onSave -> data/store.ts#save : {title} -> {receipt}\n\
             exchange app.ts#onSave -> cache/memo.ts#seen : {receipt} -> {seen}\n\
             exchange app.ts#onSave -> legacy/old.ts#keep : {receipt} -> ∅\n",
        )
        .unwrap();
        Tree::grouped(&trace, "src", Groups::parse(groups).unwrap().for_source("src"))
    }

    const GROUPS: &str = "[[group]]\nname = \"Old\"\nparent = \"src/\"\nmembers = [\"legacy\"]\n\
                          [[group]]\nname = \"Persistence\"\nparent = \"src/\"\nmembers = [\"data\", \"cach*\", \"gone\"]\n";

    #[test]
    fn a_new_group_lists_the_parents_children_and_who_holds_them() {
        let t = tree(GROUPS);
        let d = draft(&t, ".", None).unwrap();
        assert_eq!((d.parent.as_str(), d.label.as_str(), d.group.is_none(), d.ticked.len()), (".", "src", true, 0));
        let listed: Vec<(&str, Option<&str>)> = d.children.iter().map(|c| (c.id.as_str(), c.held_by.as_deref())).collect();
        assert_eq!(
            listed,
            [("app.ts", None), ("cache/", Some("Persistence")), ("data/", Some("Persistence")), ("legacy/", Some("Old")), ("ui/", None)]
        );
        drop(draft(&t, "app.ts", None).unwrap_err()); // a file holds no groups
        drop(draft(&t, "nowhere/", None).unwrap_err());
    }

    #[test]
    fn an_edited_group_ticks_its_members_and_keeps_its_patterns() {
        let t = tree(GROUPS);
        let d = draft(&t, ".", Some("group:.|persistence")).unwrap();
        assert_eq!(d.ticked, ["data/"]);
        let cache = d.children.iter().find(|c| c.id == "cache/").unwrap();
        assert_eq!((cache.held_by.as_deref(), cache.by_pattern.as_deref()), (None, Some("cach*")));
        let g = d.group.unwrap();
        assert_eq!((g.name.as_str(), g.kept), ("Persistence", vec!["cach*".to_owned(), "gone".to_owned()]));
        drop(draft(&t, ".", Some("group:.|nope")).unwrap_err());
    }

    #[test]
    fn a_save_writes_own_names_from_the_projects_root() {
        let t = tree(GROUPS);
        let edit = |group: Option<&str>, members: &[&str], kept: &[&str]| GroupEdit {
            parent: ".".into(),
            group: group.map(str::to_owned),
            name: "Front".into(),
            note: None,
            members: members.iter().map(|s| (*s).to_owned()).collect(),
            kept: kept.iter().map(|s| (*s).to_owned()).collect(),
        };
        let w = written(&t, "src", &edit(None, &["ui/", "app.ts", "ui/"], &[])).unwrap();
        assert_eq!(w, Written { parent: "src/".into(), members: vec!["ui".into(), "app.ts".into()], at: None });
        // Held by another group, not a child, or nothing at all: refused.
        assert!(written(&t, "src", &edit(None, &["data/"], &[])).unwrap_err().contains("already in Persistence"));
        assert!(written(&t, "src", &edit(None, &["ui/form.ts"], &[])).unwrap_err().contains("not in src"));
        drop(written(&t, "src", &edit(None, &[], &[])).unwrap_err());
        drop(written(&t, "src", &edit(None, &["ui/"], &["*"])).unwrap_err()); // a new group keeps nothing
        // An edit may keep its own members and its patterns, and names its place in the file.
        let w = written(&t, "src", &edit(Some("group:.|persistence"), &["data/", "ui/"], &["cach*"])).unwrap();
        assert_eq!(w.members, ["cach*", "data", "ui"]);
        assert_eq!(w.at, Some((1, "Persistence".into(), "src/".into())));
        assert_eq!(removed(&t, "src", "group:.|old").unwrap(), (0, "Old".into(), "src/".into()));
    }

    #[test]
    fn a_saved_group_is_read_back_and_drawn() {
        let dir = std::env::temp_dir().join(format!("flowmap-app-grouping-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(dir.join(".flowmap")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join(crate::project::CONFIG), "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"Host\"\n")
            .unwrap();
        let t = tree("");
        let edit = GroupEdit {
            parent: ".".into(),
            group: None,
            name: "Persistence".into(),
            note: Some("Where drafts go".into()),
            members: vec!["data/".into(), "cache/".into()],
            kept: vec![],
        };
        let w = written(&t, "src", &edit).unwrap();
        crate::project::append_group(&dir, &w.text(&edit)).unwrap();
        let p = crate::project::Project::open(&dir).unwrap();
        let again = tree(&std::fs::read_to_string(dir.join(crate::project::GROUPS)).unwrap());
        assert_eq!(p.groups.for_source("src"), again.groups().clone());
        assert_eq!(again.chain("data/store.ts#save"), [".", "group:.|persistence", "data/", "data/store.ts", "data/store.ts#save"]);
        // Edited in the panel: its members as the draft ticks them, and the comment-free file rewritten in place.
        let d = draft(&again, ".", Some("group:.|persistence")).unwrap();
        assert_eq!(d.ticked, ["cache/", "data/"]);
        let edit = GroupEdit { group: Some("group:.|persistence".into()), members: vec!["data/".into()], ..edit };
        let w = written(&again, "src", &edit).unwrap();
        crate::project::replace_group(&dir, &w.at().unwrap(), &w.text(&edit)).unwrap();
        let after = tree(&std::fs::read_to_string(dir.join(crate::project::GROUPS)).unwrap());
        assert_eq!(after.chain("cache/memo.ts#seen"), [".", "cache/", "cache/memo.ts", "cache/memo.ts#seen"]);
        drop(std::fs::remove_dir_all(dir));
    }
}
