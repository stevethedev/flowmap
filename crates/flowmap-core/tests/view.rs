//! The view query against a fixture: every box open gives the function-level trace,
//! closing the system leaves the actor and one box.

use flowmap_core::view::{BoxKind, Tree, path, view};
use flowmap_core::{Entry, Level, Options, Tier, analyze_model};
use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn views_of_a_fixture() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mutation/through-callees");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let model = analyze_model(
        &dir.join("src"),
        &entry,
        &Options::new(Tier::One, Level::Function),
    )
    .unwrap();
    let tree = Tree::from_trace(&model.trace_at(Level::Function), "demo");

    let closed = view(&model, &tree, &BTreeSet::new());
    let tops: Vec<_> = closed
        .boxes
        .iter()
        .map(|b| (b.id.as_str(), b.kind))
        .collect();
    assert!(tops.contains(&(".", BoxKind::System)));
    assert!(closed.boxes.iter().all(|b| b.parent.is_none()));
    assert!(
        closed
            .exchanges
            .iter()
            .all(|x| x.asker.starts_with("actor:") && x.answerer == ".")
    );

    let all: BTreeSet<String> = tree.nodes.keys().cloned().collect();
    let open = view(&model, &tree, &all);
    let function_level = model.trace_at(Level::Function);
    let n = function_level
        .lines
        .iter()
        .filter(|l| l.fact.starts_with("exchange "))
        .count();
    assert_eq!(open.exchanges.len(), n);
    for x in &open.exchanges {
        assert!(
            open.boxes.iter().any(|b| b.id == x.answerer),
            "{} not shown",
            x.answerer
        );
    }
    // Something is created from something: its path runs both ways.
    let note = open
        .notes
        .iter()
        .find(|n| !n.from.is_empty())
        .expect("a creates … from");
    let p = path(&open, &note.data[0]);
    assert!(p.upstream.contains(&note.from[0]));
    let q = path(&open, &note.from[0]);
    assert!(q.downstream.contains(&note.data[0]));
}

#[test]
fn search_finds_boxes_and_data_and_reveal_shows_them() {
    use flowmap_core::view::{HitKind, search};
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mutation/through-callees");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let model = analyze_model(
        &dir.join("src"),
        &entry,
        &Options::new(Tier::One, Level::Function),
    )
    .unwrap();
    let tree = Tree::from_trace(&model.trace_at(Level::Function), "demo");

    // A function inside a closed file: a whole-name match comes first.
    let hits = search(&model, &tree, "addline", 10);
    assert_eq!(hits[0].kind, HitKind::Box);
    assert_eq!(hits[0].box_id, "canvas.ts#addLine");
    assert_eq!(hits[0].detail, "canvas.ts");
    // A datum, shown where it is made.
    let hits = search(&model, &tree, "canvas", 10);
    let d = hits.iter().find(|h| h.kind == HitKind::Datum).unwrap();
    assert_eq!(d.datum.as_deref(), Some("canvas"));
    assert_eq!(d.box_id, "canvas.ts#onRender");
    // The datum's whole name matches; the file's name only starts with it.
    assert_eq!(hits[0].kind, HitKind::Datum);
    assert_eq!(hits[1].box_id, "canvas.ts");
    assert!(search(&model, &tree, "  ", 10).is_empty());

    // Revealing a box opens its containers and nothing else.
    let mut open = BTreeSet::new();
    tree.reveal(&mut open, "canvas.ts#addLine");
    assert_eq!(
        open,
        BTreeSet::from([".".to_string(), "canvas.ts".to_string()])
    );
    let v = view(&model, &tree, &open);
    assert!(v.boxes.iter().any(|b| b.id == "canvas.ts#addLine"));
}

#[test]
fn boxes_and_lines_know_where_they_are_in_the_code() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mutation/through-callees");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let model = analyze_model(
        &dir.join("src"),
        &entry,
        &Options::new(Tier::One, Level::Function),
    )
    .unwrap();
    // A function where it starts; its file at the top; a folder or an actor nowhere.
    assert_eq!(
        model.code_of("canvas.ts#addLine").as_deref(),
        Some("canvas.ts:13")
    );
    assert_eq!(model.code_of("canvas.ts").as_deref(), Some("canvas.ts:1"));
    assert_eq!(model.code_of("actor:Host"), None);
    // A line is each call it stands for: paint calls addLine once, in its loop.
    let all = |b: &str| b.to_string();
    assert_eq!(
        model.calls_between(&all, "canvas.ts#paint", "canvas.ts#addLine"),
        ["canvas.ts:10"]
    );
    // With the file closed, the calls inside it fold into the file.
    let file = |b: &str| {
        if b.starts_with("actor:") {
            b.to_string()
        } else {
            "canvas.ts".to_string()
        }
    };
    assert_eq!(
        model.calls_between(&file, "canvas.ts", "canvas.ts"),
        ["canvas.ts:5", "canvas.ts:10"]
    );
}
