//! Fixture harness (spec: "How to use this spec").
//!
//! For every `fixtures/<rule>/<name>/` with an `entry.json`, and every golden it has
//! (`expected.trace`, `expected.level-file.trace`, ...), runs the analyzer at Tier 1 and
//! Tier 2 and diffs each run against the golden's lines for that tier. Rust fixtures
//! (`fixtures/rust/`) are crates, read at Tier 1 both times: Rust has no Tier 2.
//!
//! - Goldens listed in `fixtures/PENDING` must FAIL; once one passes, this test fails
//!   until its line is deleted, so progress is always recorded. A function-level golden is
//!   listed by fixture name (`identity/rename`), a closed-box one with its level
//!   (`identity/rename@file`).
//! - `FLOWMAP_BLESS=1 cargo test --test fixtures` rewrites goldens from the analyzer's output.
//! - `FLOWMAP_FIXTURE=identity/rename` runs one fixture.

#![expect(clippy::unwrap_used, reason = "test helpers fail the test the same way the tests do")]

use flowmap_core::catalog::Catalog;
use flowmap_core::{Entry, Level, Options, Tier, Trace, analyze};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// The pinned TypeScript compiler, installed by `npm ci --ignore-scripts` in `sidecar/`.
fn tsc() -> Option<PathBuf> {
    flowmap_core::tsgo::dev_binary(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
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
            let skip = p.file_name().is_some_and(|n| n == "_stubs" || n == "src");
            if p.is_dir() && !skip {
                stack.push(p);
            }
        }
    }
    out.sort();
    out
}

fn rel(root: &Path, dir: &Path) -> String {
    dir.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/")
}

fn pending(root: &Path) -> BTreeSet<String> {
    fs::read_to_string(root.join("PENDING"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

/// Line diff of two canonical traces: `-` expected only, `+` produced only.
fn diff(expected: &Trace, got: &Trace) -> String {
    let e: Vec<String> = expected.lines.iter().map(ToString::to_string).collect();
    let g: Vec<String> = got.lines.iter().map(ToString::to_string).collect();
    let mut out = String::new();
    for l in &e {
        if !g.contains(l) {
            writeln!(out, "  - {l}").unwrap();
        }
    }
    for l in &g {
        if !e.contains(l) {
            writeln!(out, "  + {l}").unwrap();
        }
    }
    out
}

/// Runs one fixture at one level. Ok(()) when both tiers match the golden.
fn run(dir: &Path, level: Level, bless: bool) -> Result<(), String> {
    let golden_path = dir.join(level.golden_name());
    let text = fs::read_to_string(&golden_path).map_err(|e| e.to_string())?;
    let golden = Trace::parse(&text).map_err(|e| format!("{}: {e}", golden_path.display()))?;
    if !golden.is_canonical() && !bless {
        return Err(format!("{} is not in canonical order; expected:\n{}", golden_path.display(), golden.canonical()));
    }
    let entry = Entry::load(&dir.join("entry.json")).map_err(|e| e.to_string())?;
    // A Rust fixture is a crate: its `Cargo.toml` beside `entry.json`, its code under `src/`. Others are `src/`.
    let src = if dir.join("Cargo.toml").is_file() { dir.to_path_buf() } else { dir.join("src") };
    let tsconfig = Some(dir.join("tsconfig.json")).filter(|p| p.is_file());
    // A fixture may extend the built-in catalog, as a project does in .flowmap/catalog.toml.
    let catalog = match fs::read_to_string(dir.join("catalog.toml")) {
        Ok(text) => flowmap_core::builtin_catalog().with(Catalog::parse(&text)?),
        Err(_) => flowmap_core::builtin_catalog(),
    };
    // And name data, as the app's .flowmap/names.toml does for one use case (Rule 2.11).
    let names = match fs::read_to_string(dir.join("names.toml")) {
        Ok(text) => flowmap_core::flow::Names::parse(&text)?,
        Err(_) => flowmap_core::flow::Names::default(),
    };
    let mut runs = Vec::new();
    for tier in [Tier::One, Tier::Two] {
        let opts =
            Options { tsconfig: tsconfig.clone(), tsc: tsc(), catalog: catalog.clone(), names: names.clone(), ..Options::new(tier, level) };
        let got = analyze(&src, &entry, &opts).map_err(|e| format!("tier {tier:?}: {e}"))?.canonical();
        runs.push(got);
    }
    if bless {
        let [one, two] = runs.as_slice() else {
            return Err(format!("expected a trace from each tier, got {}", runs.len()));
        };
        let merged = Trace::merge_tiers(one, two);
        fs::write(&golden_path, merged.to_string()).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let mut report = String::new();
    for (tier, got) in [Tier::One, Tier::Two].into_iter().zip(&runs) {
        let want = golden.for_tier(tier);
        if &want != got {
            write!(report, "tier {tier:?}:\n{}", diff(&want, got)).unwrap();
        }
    }
    if report.is_empty() { Ok(()) } else { Err(report) }
}

#[test]
fn fixtures() {
    let root = fixtures_root();
    let only = std::env::var("FLOWMAP_FIXTURE").ok();
    let bless = std::env::var_os("FLOWMAP_BLESS").is_some();
    let pending = pending(&root);
    let dirs = fixture_dirs(&root);
    assert!(!dirs.is_empty(), "no fixtures under {}", root.display());

    let names: BTreeSet<String> = dirs.iter().map(|d| rel(&root, d)).collect();
    let mut problems = Vec::new();
    for p in &pending {
        if !names.contains(p.split('@').next().unwrap_or(p)) {
            problems.push(format!("PENDING lists `{p}`, which is not a fixture"));
        }
    }

    let (mut passed, mut still_pending) = (0, 0);
    for dir in &dirs {
        let name = rel(&root, dir);
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        for level in [Level::Function, Level::File, Level::Folder] {
            if !dir.join(level.golden_name()).is_file() {
                continue;
            }
            let key = match level {
                Level::Function => name.clone(),
                Level::File => format!("{name}@file"),
                Level::Folder => format!("{name}@folder"),
            };
            let label = format!("{name} ({})", level.golden_name());
            match (run(dir, level, bless), pending.contains(&key)) {
                (Ok(()), false) => passed += 1,
                (Ok(()), true) => problems.push(format!("{label} now passes: delete `{key}` from fixtures/PENDING")),
                (Err(_), true) => still_pending += 1,
                (Err(e), false) => problems.push(format!("{label} failed:\n{e}")),
            }
        }
    }
    eprintln!("fixtures: {passed} passing, {still_pending} pending");
    assert!(problems.is_empty(), "\n{}", problems.join("\n\n"));
}

/// Goldens must parse and be canonical even while the analyzer cannot produce them.
#[test]
fn goldens_are_canonical() {
    let root = fixtures_root();
    for dir in fixture_dirs(&root) {
        Entry::load(&dir.join("entry.json")).unwrap();
        for level in [Level::Function, Level::File, Level::Folder] {
            let p = dir.join(level.golden_name());
            let Ok(text) = fs::read_to_string(&p) else {
                continue;
            };
            let t = Trace::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            assert!(t.is_canonical(), "{} is not canonical", p.display());
            assert_eq!(t.to_string(), text, "{} is not byte-canonical", p.display());
        }
    }
}
