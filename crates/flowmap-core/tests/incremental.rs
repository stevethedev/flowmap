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

/// A small deterministic generator, so a failing sequence can be replayed from its seed.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

fn fixture_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if dir.join("entry.json").is_file() {
            out.push(dir);
            continue;
        }
        for e in fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            let skip = p
                .file_name()
                .is_some_and(|n| n == "_stubs" || n == "src" || n == "acceptance");
            if p.is_dir() && !skip {
                stack.push(p);
            }
        }
    }
    out.sort();
    out
}

fn sources(src: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![src.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .is_some_and(|x| x == "ts" || x == "tsx" || x == "js")
            {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// What a run gave: the trace, or the error, so a step that breaks the code must break both.
fn outcome(r: Result<flowmap_core::flow::Model, flowmap_core::AnalyzeError>) -> String {
    match r {
        Ok(m) => m.trace_at(Level::Function).to_string(),
        Err(e) => format!("error: {e}"),
    }
}

/// Design, "Core invariant": random sequences of edits, creates, deletes and renames; after
/// each step the kept compiler's trace must equal a fresh analysis. `FLOWMAP_SEED` replays
/// one seed; `FLOWMAP_STEPS` sets the number of steps per fixture (default 4).
#[test]
fn random_edit_sequences_match_a_fresh_analysis() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tsc =
        dev_binary(&repo).expect("Tier 2 needs sidecar/node_modules (npm ci --ignore-scripts)");
    let seed: u64 = std::env::var("FLOWMAP_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20261209);
    let steps: usize = std::env::var("FLOWMAP_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4);
    let tmp = std::env::temp_dir().join(format!("flowmap-random-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    copy_dir(&repo.join("fixtures/_stubs"), &tmp.join("fixtures/_stubs"));
    let root = repo.join("fixtures");
    let mut failures = Vec::new();
    for (n, from) in fixture_dirs(&root).into_iter().enumerate() {
        let name = from
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let dir = tmp.join("fixtures").join(&name);
        copy_dir(&from, &dir);
        let src = dir.join("src");
        let entry = Entry::load(&dir.join("entry.json")).unwrap();
        let catalog = match fs::read_to_string(dir.join("catalog.toml")) {
            Ok(text) => flowmap_core::catalog::Catalog::builtin()
                .with(flowmap_core::catalog::Catalog::parse(&text).unwrap()),
            Err(_) => flowmap_core::catalog::Catalog::builtin(),
        };
        let opts = Options {
            tsconfig: Some(dir.join("tsconfig.json")),
            tsc: Some(tsc.clone()),
            catalog,
            ..Options::new(Tier::Two, Level::Function)
        };
        let mut rng = Lcg(seed ^ (n as u64).wrapping_mul(0x9E3779B97F4A7C15));
        let mut kept = open_tsgo(&opts).unwrap();
        // Prime the kept compiler, as the app does on open.
        let _ = analyze_with(&src, &entry, &opts, Some(&mut kept));
        let entry_file = entry.entry.split('#').next().unwrap_or("").to_string();
        let mut extras: Vec<PathBuf> = Vec::new();
        let mut removed: Option<(PathBuf, String)> = None;
        let mut log = Vec::new();
        for step in 0..steps {
            let mut changes = FileChanges::default();
            let canon = |p: &Path| fs::canonicalize(p).unwrap();
            let files = sources(&src);
            match rng.below(6) {
                // Edit: a comment or blank line changes the text, not the meaning.
                0 | 1 => {
                    let f = &files[rng.below(files.len())];
                    let mut text = fs::read_to_string(f).unwrap();
                    text.push_str(&format!("\n// edit {step}\n"));
                    fs::write(f, text).unwrap();
                    log.push(format!("edit {}", f.file_name().unwrap().to_string_lossy()));
                    changes.changed.push(canon(f));
                }
                // Create a file nothing imports yet.
                2 => {
                    let f = src.join(format!("extra{step}.ts"));
                    fs::write(
                        &f,
                        format!("export function extra{step}(x: number) {{ return x + 1; }}\n"),
                    )
                    .unwrap();
                    log.push(format!(
                        "create {}",
                        f.file_name().unwrap().to_string_lossy()
                    ));
                    changes.created.push(canon(&f));
                    extras.push(f);
                }
                // Rename a created file: a delete and a create.
                3 if !extras.is_empty() => {
                    let i = rng.below(extras.len());
                    let old = extras.remove(i);
                    let new = src.join(format!("moved{step}.ts"));
                    changes.deleted.push(canon(&old));
                    fs::rename(&old, &new).unwrap();
                    changes.created.push(canon(&new));
                    log.push(format!(
                        "rename {} -> {}",
                        old.file_name().unwrap().to_string_lossy(),
                        new.file_name().unwrap().to_string_lossy()
                    ));
                    extras.push(new);
                }
                // Delete a file the use case imports, then put it back on a later step.
                4 | 5 if removed.is_none() => {
                    let real: Vec<&PathBuf> = files
                        .iter()
                        .filter(|f| !extras.contains(f) && !f.ends_with(&entry_file))
                        .collect();
                    if let Some(f) = real.get(rng.below(real.len())).map(|f| (*f).clone()) {
                        let text = fs::read_to_string(&f).unwrap();
                        changes.deleted.push(canon(&f));
                        fs::remove_file(&f).unwrap();
                        log.push(format!(
                            "delete {}",
                            f.file_name().unwrap().to_string_lossy()
                        ));
                        removed = Some((f, text));
                    } else {
                        continue;
                    }
                }
                _ => {
                    if let Some((f, text)) = removed.take() {
                        fs::write(&f, text).unwrap();
                        log.push(format!(
                            "restore {}",
                            f.file_name().unwrap().to_string_lossy()
                        ));
                        changes.created.push(canon(&f));
                    } else if let Some(f) = extras.pop() {
                        changes.deleted.push(canon(&f));
                        fs::remove_file(&f).unwrap();
                        log.push(format!(
                            "delete {}",
                            f.file_name().unwrap().to_string_lossy()
                        ));
                    } else {
                        continue;
                    }
                }
            }
            kept.update(&changes).unwrap();
            let incremental = outcome(analyze_with(&src, &entry, &opts, Some(&mut kept)));
            let fresh = outcome(analyze_model(&src, &entry, &opts));
            if incremental != fresh {
                failures.push(format!(
                    "{name} (seed {seed}) after: {}\n--- kept\n{incremental}\n--- fresh\n{fresh}",
                    log.join(", ")
                ));
                break;
            }
        }
    }
    let _ = fs::remove_dir_all(&tmp);
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
