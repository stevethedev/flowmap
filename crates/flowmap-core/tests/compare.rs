//! Comparing a use case at two commits (design: Comparing commits).

use flowmap_core::compare::{Change, compare, summary};
use flowmap_core::view::Tree;
use flowmap_core::{Entry, Level, Options, Tier, analyze_model};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compare")
}

fn model(src: &Path) -> (flowmap_core::flow::Model, Tree) {
    let entry = Entry::load(&dir().join("use-case.json")).unwrap();
    let m = analyze_model(src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let t = Tree::from_trace(&m.trace_at(Level::Function), "src");
    (m, t)
}

#[test]
fn what_was_added_changed_and_is_gone() {
    let (then, tt) = model(&dir().join("then"));
    let (now, tn) = model(&dir().join("now"));
    let all: BTreeSet<String> = tn.nodes.keys().cloned().collect();
    let c = compare(&then, &tt, &now, &tn, &all);
    assert_eq!(
        summary(&c),
        "\
+ box rules.ts
+ box rules.ts#validate
~ box app.ts#save
~ box store.ts#persist
~ actor:Host -> app.ts#save : {draft, user} -> {receipt} (was {draft} -> {receipt})
+ app.ts#save -> rules.ts#validate : {draft} -> {record}
~ app.ts#save -> store.ts#persist : {record, user} -> {receipt} (was {record} -> {receipt})
"
    );
    // The same at a glance, with the files closed: the new file, and the changed lines.
    let closed = BTreeSet::from([".".to_string()]);
    let c = compare(&then, &tt, &now, &tn, &closed);
    assert!(
        c.boxes
            .iter()
            .any(|b| b.id == "rules.ts" && b.change == Change::Added)
    );
    assert!(
        c.exchanges
            .iter()
            .any(|x| x.answerer == "rules.ts" && x.change == Change::Added)
    );
    // Nothing differs from itself.
    assert!(compare(&now, &tn, &now, &tn, &all).is_empty());
}

#[test]
fn an_earlier_commit_reads_as_that_code() {
    // A repository made here: the fixture's two versions as two commits.
    let tmp = std::env::temp_dir().join(format!("flowmap-history-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let src = tmp.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&tmp)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    if !git(&["init", "-q"]) {
        eprintln!("no git: skipped");
        return;
    }
    let copy = |from: &str| {
        for f in std::fs::read_dir(&src).unwrap() {
            std::fs::remove_file(f.unwrap().path()).unwrap();
        }
        for f in std::fs::read_dir(dir().join(from)).unwrap() {
            let p = f.unwrap().path();
            std::fs::copy(&p, src.join(p.file_name().unwrap())).unwrap();
        }
    };
    copy("then");
    assert!(git(&["add", "-A"]) && git(&["commit", "-q", "-m", "then"]));
    copy("now");
    assert!(git(&["add", "-A"]) && git(&["commit", "-q", "-m", "now"]));

    let commits = flowmap_core::history::commits(&src, 10).unwrap();
    let titles: Vec<&str> = commits.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["now", "then"]);
    let sources = flowmap_core::history::sources_at(&src, &commits[1].id).unwrap();
    let entry = Entry::load(&dir().join("use-case.json")).unwrap();
    let root = std::fs::canonicalize(&src).unwrap();
    let at = flowmap_core::analyze_sources(
        &sources,
        &root,
        &entry,
        &Options::new(Tier::One, Level::Function),
    )
    .unwrap();
    let (then, _) = model(&dir().join("then"));
    assert_eq!(
        at.trace_at(Level::Function).to_string(),
        then.trace_at(Level::Function).to_string()
    );
    assert!(flowmap_core::history::sources_at(&src, "0123456789abcdef").is_err());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn a_closed_box_changed_inside() {
    // Only store.ts's insides differ: closed, its own lines are the same.
    let (then, tt) = model(&dir().join("then"));
    let (now, tn) = model(&dir().join("refactored"));
    let open = BTreeSet::from([".".to_string(), "app.ts".to_string()]);
    let c = compare(&then, &tt, &now, &tn, &open);
    assert_eq!(summary(&c), "* box store.ts\n");
}
