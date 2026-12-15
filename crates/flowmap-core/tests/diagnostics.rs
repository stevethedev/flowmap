//! A run's diagnostics: files read, syntax errors with their line, workspace imports and
//! how many resolve, outside packages, and stage times.

use flowmap_core::{Entry, Level, Options, Tier, analyze_model};
use std::fs;
use std::path::Path;

#[test]
fn diagnostics_count_files_imports_and_broken_files() {
    let tmp = std::env::temp_dir().join(format!("flowmap-diag-{}", std::process::id()));
    let src = tmp.join("src");
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("app.ts"),
        "import { make } from './cards';\nimport { gone } from './missing';\nimport React from 'react';\n\
         export function onSubmit(name: string) {\n  return make(name);\n}\n",
    )
    .unwrap();
    fs::write(src.join("cards.ts"), "export function make(name: string) {\n  const card = { name };\n  return card;\n}\n").unwrap();
    fs::write(src.join("draft.ts"), "export const x = {\n  a: 1,\n  b: (\n}\n").unwrap();
    let entry: Entry = serde_json::from_str(r#"{ "entry": "app.ts#onSubmit", "actor": "Host" }"#).unwrap();
    let model = analyze_model(Path::new(&src), &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let d = &model.diagnostics;
    drop(fs::remove_dir_all(&tmp));
    assert_eq!(d.files, 3);
    assert_eq!((d.imports, d.resolved), (2, 1), "{d:?}");
    assert_eq!(d.unresolved[0].specifier, "./missing");
    assert_eq!(d.packages, 1);
    assert_eq!(d.broken.len(), 1, "{d:?}");
    assert_eq!(d.broken[0].file, "draft.ts");
    assert!(d.broken[0].line >= 3, "{d:?}");
    let names: Vec<&str> = d.stages.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["load", "parse", "index", "tsc open", "walk"]);
}

#[test]
fn analyze_many_reports_broken_files_on_each_model() {
    let tmp = std::env::temp_dir().join(format!("flowmap-diag-many-{}", std::process::id()));
    let src = tmp.join("src");
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("app.ts"), "export function onSubmit(name: string) {\n  return name;\n}\n").unwrap();
    fs::write(src.join("draft.ts"), "export const x = {\n  a: 1,\n  b: (\n}\n").unwrap();
    let entry: Entry = serde_json::from_str(r#"{ "entry": "app.ts#onSubmit", "actor": "Host" }"#).unwrap();
    let cases = [(entry.clone(), flowmap_core::flow::Names::default()), (entry, flowmap_core::flow::Names::default())];
    let many = flowmap_core::analyze_many(&src, &cases, &flowmap_core::catalog::Catalog::default()).unwrap();
    drop(fs::remove_dir_all(&tmp));
    assert_eq!(many.len(), 2);
    for model in many {
        let d = model.unwrap().diagnostics;
        assert_eq!(d.files, 2, "{d:?}");
        assert_eq!(d.broken.len(), 1, "{d:?}");
        assert_eq!(d.broken[0].file, "draft.ts");
    }
}
