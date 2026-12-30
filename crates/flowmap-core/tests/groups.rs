//! Groups (spec: Rule 10.6) on fixtures/groups/project: `data/` and `cache/` named "Persistence".

#![expect(clippy::unwrap_used, reason = "test helpers fail the test the same way the tests do")]

use flowmap_core::groups::Groups;
use flowmap_core::view::{self, BoxKind, Tree};
use flowmap_core::{Entry, Level, Options, Tier, Trace, analyze_model};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const GROUP: &str = "group:.|persistence";

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/groups/project")
}

fn model() -> flowmap_core::flow::Model {
    let entry = Entry::load(&dir().join("use-case.json")).unwrap();
    analyze_model(&dir().join("src"), &entry, &Options::new(Tier::One, Level::Function)).unwrap()
}

/// The fixture's groups as a use case over `src/` sees them.
fn groups() -> Groups {
    Groups::parse(&std::fs::read_to_string(dir().join("groups.toml")).unwrap()).unwrap().for_source("src")
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn a_closed_group_is_its_members_folded_into_one_box() {
    let m = model();
    let plain = Tree::from_trace(&m.trace_at(Level::Function), "src");
    let grouped = Tree::grouped(&m.trace_at(Level::Function), "src", groups());
    let open = set(&["."]);
    let got = m.trace(&|b: &str| grouped.fold(b, &open)).canonical();
    // Rules 10.2 and 10.3 at the group's edge: the folders' own lines, each folder named as the group.
    let folders = m.trace(&|b: &str| plain.fold(b, &open)).to_string();
    let renamed: String =
        folders.lines().map(|l| l.replace(" data/ ", &format!(" {GROUP} ")).replace(" cache/ ", &format!(" {GROUP} ")) + "\n").collect();
    assert_eq!(got, Trace::parse(&renamed).unwrap().canonical());
    assert!(got.to_string().contains(&format!("exchange app.ts -> {GROUP} : {{title}} -> {{receipt}}")), "{got}");
    // The exchange between the members' files is inside the group: open the group and its folders to see it.
    let deep = m.trace(&|b: &str| grouped.fold(b, &set(&[".", GROUP, "data/"]))).to_string();
    assert!(deep.contains("exchange data/store.ts -> data/disk.ts : {title} -> {receipt}"), "{deep}");
    assert!(!got.to_string().contains("data/disk.ts"));
}

#[test]
fn the_view_draws_the_group_with_its_name_note_and_members() {
    let m = model();
    let tree = Tree::grouped(&m.trace_at(Level::Function), "src", groups());
    let v = view::view(&m, &tree, &set(&["."]));
    let g = v.boxes.iter().find(|b| b.id == GROUP).unwrap();
    assert_eq!(
        (g.kind, g.label.as_str(), g.note.as_deref(), g.open),
        (BoxKind::Group, "Persistence", Some("Where a saved draft ends up"), false)
    );
    assert_eq!(g.parent.as_deref(), Some("."));
    assert_eq!(v.members, [(GROUP.to_owned(), vec!["cache/".to_owned(), "data/".to_owned()])]);
    // Its members do not show until it opens; ui/ is not in it.
    assert!(v.boxes.iter().all(|b| b.id != "data/" && b.id != "cache/"));
    assert!(v.boxes.iter().any(|b| b.id == "ui/" && b.parent.as_deref() == Some(".")));
    let mut open = set(&["."]);
    tree.open(&mut open, GROUP);
    let v = view::view(&m, &tree, &open);
    assert!(v.boxes.iter().any(|b| b.id == "data/" && b.parent.as_deref() == Some(GROUP)));
}

#[test]
fn without_groups_the_boxes_are_the_folders() {
    let m = model();
    let plain = Tree::from_trace(&m.trace_at(Level::Function), "src");
    let none = Tree::grouped(&m.trace_at(Level::Function), "src", Groups::default());
    // Groups of a folder the use case does not analyze apply to none of its boxes.
    let elsewhere = Tree::grouped(&m.trace_at(Level::Function), "src", groups().for_source("src/data"));
    for t in [&none, &elsewhere] {
        for open in [set(&[]), set(&["."]), plain.nodes.keys().cloned().collect()] {
            assert_eq!(view::view(&m, &plain, &open), view::view(&m, t, &open));
        }
    }
}

#[test]
fn a_group_whose_members_are_gone_is_reported() {
    let g = Groups::parse(&std::fs::read_to_string(dir().join("groups.toml")).unwrap()).unwrap();
    let children = |parent: &str| -> Option<Vec<String>> {
        let rel = if parent == "." { String::new() } else { parent.to_owned() };
        let entries = std::fs::read_dir(dir().join(rel)).ok()?;
        Some(entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
    };
    let problems: Vec<(String, String)> = g.check(&children).into_iter().map(|p| (p.group, p.problem)).collect();
    assert_eq!(problems, [("Old storage".to_owned(), "`legacy` matches nothing in `src/`".to_owned())]);
}

#[test]
fn search_names_a_members_group_by_its_name() {
    let m = model();
    let tree = Tree::grouped(&m.trace_at(Level::Function), "src", groups());
    let hits = view::search(&m, &tree, "data", 10);
    let data = hits.iter().find(|h| h.box_id == "data/").unwrap();
    assert_eq!(data.detail, "Persistence");
    // Deeper boxes still say which folder they are in.
    let store = view::search(&m, &tree, "store.ts", 10).into_iter().find(|h| h.box_id == "data/store.ts").unwrap();
    assert_eq!(store.detail, "data/");
}
