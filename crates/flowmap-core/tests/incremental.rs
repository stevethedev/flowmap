//! A compiler kept between analyses and told what changed gives the same trace as a fresh
//! one (design: Incremental). Needs sidecar/node_modules, like the Tier 2 fixtures.

use flowmap_core::tsgo::{FileChanges, dev_binary};
use flowmap_core::{Entry, Level, Options, Tier, analyze_model, analyze_with, open_tsgo};
use std::fs;
use std::path::{Path, PathBuf};

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}

#[test]
fn kept_compiler_matches_a_fresh_one_after_an_edit() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tsc =
        dev_binary(&repo).expect("Tier 2 needs sidecar/node_modules (npm ci --ignore-scripts)");
    let tmp = std::env::temp_dir().join(format!("flowmap-incremental-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    copy_dir(&repo.join("fixtures/_stubs"), &tmp.join("fixtures/_stubs"));
    let dir: PathBuf = tmp.join("fixtures/tier2/typed-callback-prop");
    copy_dir(&repo.join("fixtures/tier2/typed-callback-prop"), &dir);

    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let opts = Options {
        tsconfig: Some(dir.join("tsconfig.json")),
        tsc: Some(tsc),
        ..Options::new(Tier::Two, Level::Function)
    };
    let src = dir.join("src");
    let mut kept = open_tsgo(&opts).unwrap();
    let before = analyze_with(&src, &entry, &opts, Some(&mut kept))
        .unwrap()
        .trace_at(Level::Function);
    assert!(before.to_string().contains("App.onExport"), "{before}");

    // Rename the method and the type that points at it: only Tier 2 can follow this.
    let app = src.join("App.ts");
    let modal = src.join("Modal.tsx");
    fs::write(
        &app,
        fs::read_to_string(&app)
            .unwrap()
            .replace("onExport(doc", "exportDoc(doc"),
    )
    .unwrap();
    fs::write(
        &modal,
        fs::read_to_string(&modal)
            .unwrap()
            .replace("App[\"onExport\"]", "App[\"exportDoc\"]"),
    )
    .unwrap();
    let changes = FileChanges {
        changed: vec![
            fs::canonicalize(&app).unwrap(),
            fs::canonicalize(&modal).unwrap(),
        ],
        ..FileChanges::default()
    };
    kept.update(&changes).unwrap();
    let incremental = analyze_with(&src, &entry, &opts, Some(&mut kept))
        .unwrap()
        .trace_at(Level::Function);
    let fresh = analyze_model(&src, &entry, &opts)
        .unwrap()
        .trace_at(Level::Function);
    let _ = fs::remove_dir_all(&tmp);
    assert!(fresh.to_string().contains("App.exportDoc"), "{fresh}");
    assert_eq!(incremental.to_string(), fresh.to_string());
}
