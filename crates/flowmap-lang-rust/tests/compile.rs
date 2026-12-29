//! The Rust fixtures are Rust: each one's crate compiles (`rustc --emit=metadata`, nothing linked or run), its
//! dependencies the stubs in `fixtures/_stubs/rust/`. These are Flowmap's own files; no analyzed code is compiled.

#![expect(clippy::unwrap_used, reason = "test helpers fail the test the same way the tests do")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// Every folder under `fixtures/rust/` that is a crate.
fn crates(dir: &Path, out: &mut Vec<PathBuf>) {
    if dir.join("Cargo.toml").is_file() {
        out.push(dir.to_path_buf());
        return;
    }
    for e in fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            crates(&e.path(), out);
        }
    }
}

fn rustc() -> Command {
    Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
}

/// Compiles `file` as a library named `name` into `out`, with `externs` (name, `.rmeta`); the compiler's errors
/// when it fails.
fn compile(file: &Path, name: &str, out: &Path, externs: &[(String, PathBuf)]) -> Result<PathBuf, String> {
    let meta = out.join(format!("lib{name}.rmeta"));
    let mut cmd = rustc();
    cmd.args(["--edition", "2024", "--crate-type", "lib", "--emit=metadata", "--cap-lints", "allow", "--crate-name", name]);
    cmd.arg("-o").arg(&meta).arg(file);
    for (dep, rmeta) in externs {
        cmd.arg("--extern").arg(format!("{dep}={}", rmeta.display()));
    }
    let run = cmd.output().map_err(|e| format!("rustc did not start: {e}"))?;
    if run.status.success() { Ok(meta) } else { Err(String::from_utf8_lossy(&run.stderr).into_owned()) }
}

#[test]
fn every_rust_fixture_compiles() {
    let root = fixtures_root();
    let mut dirs = Vec::new();
    crates(&root.join("rust"), &mut dirs);
    dirs.sort();
    assert!(!dirs.is_empty(), "no Rust fixtures under {}", root.join("rust").display());
    let out = std::env::temp_dir().join(format!("flowmap-rust-fixtures-{}", std::process::id()));
    fs::create_dir_all(&out).unwrap();
    let mut failed = Vec::new();
    for dir in &dirs {
        let manifest: toml::Table = fs::read_to_string(dir.join("Cargo.toml")).unwrap().parse().unwrap();
        let package = manifest.get("package").and_then(toml::Value::as_table).expect("a fixture's Cargo.toml has [package]");
        let name = package.get("name").and_then(toml::Value::as_str).expect("a fixture's package has a name").replace('-', "_");
        let deps: Vec<String> =
            manifest.get("dependencies").and_then(toml::Value::as_table).map(|d| d.keys().cloned().collect()).unwrap_or_default();
        let externs: Vec<(String, PathBuf)> = deps
            .iter()
            .map(|dep| {
                let dep = dep.replace('-', "_");
                let stub = root.join("_stubs/rust").join(format!("{dep}.rs"));
                let rmeta = compile(&stub, &dep, &out, &[]).unwrap_or_else(|e| panic!("stub {}: {e}", stub.display()));
                (dep, rmeta)
            })
            .collect();
        let rel = dir.strip_prefix(&root).unwrap().display().to_string();
        if let Err(e) = compile(&dir.join("src/lib.rs"), &name, &out, &externs) {
            failed.push(format!("{rel}:\n{e}"));
        }
    }
    fs::remove_dir_all(&out).unwrap();
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}
