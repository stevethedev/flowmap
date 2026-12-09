//! Git history replay (design: "Core invariant: incremental equals full rebuild"): index a
//! corpus at commit N, apply the next commits one by one to a kept compiler as the app's
//! watcher would report them, and compare with a cold analysis of the last commit.
//!
//! Prepare once with `scripts/replay-prep.sh <excalidraw checkout> <dir> 50`, then run with
//! `FLOWMAP_REPLAY=<dir>`. `FLOWMAP_REPLAY_EVERY=1` also compares after every commit.
//! The run changes `<dir>/base`; prepare again to replay again.

use flowmap_core::tsgo::{FileChanges, dev_binary, is_source};
use flowmap_core::{AnalyzeError, Entry, Level, Options, Tier, analyze_model, analyze_with};
use std::fs;
use std::path::{Path, PathBuf};

fn outcome(r: Result<flowmap_core::flow::Model, AnalyzeError>) -> String {
    match r {
        Ok(m) => m.trace_at(Level::Function).to_string(),
        Err(e) => format!("error: {e}"),
    }
}

/// The real path the compiler knows a file by, also for a file that is gone.
fn real(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| {
        let dir = fs::canonicalize(p.parent().unwrap()).unwrap();
        dir.join(p.file_name().unwrap())
    })
}

#[test]
fn excalidraw_history_replay() {
    let Some(dir) = std::env::var_os("FLOWMAP_REPLAY").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_REPLAY to a folder made by scripts/replay-prep.sh");
        return;
    };
    let every = std::env::var_os("FLOWMAP_REPLAY_EVERY").is_some();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let base = dir.join("base");
    // The acceptance use case, which has a line in the Tier 2 trace only once its site
    // exists (the last commit adds it), and the same one without its site: every DOM event
    // of the dialog is then an entry, whatever the line numbers.
    let exact =
        Entry::load(&repo.join("fixtures/acceptance/excalidraw-export-png/entry.json")).unwrap();
    let every_event = Entry {
        site: None,
        ..exact.clone()
    };
    let entries = [exact, every_event];
    let src = base.join("packages/excalidraw");
    let opts = Options {
        tsconfig: Some(base.join("tsconfig.json")),
        tsc: Some(dev_binary(&repo).expect("Tier 2 needs sidecar/node_modules")),
        ..Options::new(Tier::Two, Level::Function)
    };
    let mut kept = flowmap_core::open_tsgo(&opts).unwrap();
    let _ = analyze_with(&src, &entries[0], &opts, Some(&mut kept));

    let mut steps: Vec<PathBuf> = fs::read_dir(dir.join("steps"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    steps.sort();
    let (mut reopened, mut slowest) = (0, 0u128);
    for step in &steps {
        let commit = fs::read_to_string(step.join("commit")).unwrap();
        let mut changes = FileChanges::default();
        for line in fs::read_to_string(step.join("changes.txt"))
            .unwrap()
            .lines()
        {
            let (kind, path) = line.split_once('\t').unwrap();
            let at = base.join(path);
            match kind {
                "D" => {
                    let r = real(&at);
                    let _ = fs::remove_file(&at);
                    if is_source(&r) {
                        changes.deleted.push(r);
                    }
                }
                _ => {
                    let existed = at.exists();
                    fs::create_dir_all(at.parent().unwrap()).unwrap();
                    fs::copy(step.join("files").join(path), &at).unwrap();
                    let r = real(&at);
                    if is_source(&r) {
                        if existed {
                            changes.changed.push(r)
                        } else {
                            changes.created.push(r)
                        }
                    }
                }
            }
        }
        if changes.is_empty() {
            continue;
        }
        let started = std::time::Instant::now();
        // As the app does: a changed tsconfig or package.json starts the compiler afresh.
        if changes.touches_config() {
            kept = flowmap_core::open_tsgo(&opts).unwrap();
            reopened += 1;
        } else {
            kept.update(&changes).unwrap();
        }
        let incremental: String = entries
            .iter()
            .map(|e| outcome(analyze_with(&src, e, &opts, Some(&mut kept))))
            .collect::<Vec<_>>()
            .join("\n---\n");
        slowest = slowest.max(started.elapsed().as_millis());
        let last = step == steps.last().unwrap();
        if every || last {
            let fresh: String = entries
                .iter()
                .map(|e| outcome(analyze_model(&src, e, &opts)))
                .collect::<Vec<_>>()
                .join("\n---\n");
            assert!(
                incremental == fresh,
                "after {} ({}):\n--- kept\n{incremental}\n--- fresh\n{fresh}",
                step.file_name().unwrap().to_string_lossy(),
                commit.trim()
            );
        }
    }
    eprintln!(
        "replayed {} commits; compiler reopened {reopened} times; slowest re-analysis {slowest} ms",
        steps.len()
    );
}
