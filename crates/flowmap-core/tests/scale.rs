//! Scale benchmark on vscode (design: "Benchmarks, tracked on every change"): a cold
//! Tier 1 analysis of the whole checkout, its time and peak memory. Set FLOWMAP_VSCODE to
//! a checkout (a shallow clone is enough); run in release: `cargo test --release --test scale`.
//!
//! Baseline, 2026-12-09, vscode at 2f1e4418 (16,572 files), on a 2-core Linux machine:
//! about 4.2 s and 2.0 GB peak. The test fails well above that, as a regression guard;
//! FLOWMAP_SCALE_SECONDS and FLOWMAP_SCALE_MB override the limits.

use flowmap_core::{Entry, Level, Options, Tier, analyze};
use std::path::PathBuf;

/// Peak resident memory of this process in MB, where the OS reports it (Linux).
fn peak_mb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024)
}

fn limit(var: &str, default: u64) -> u64 {
    std::env::var(var)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[test]
fn vscode_cold_index() {
    let Some(corpus) = std::env::var_os("FLOWMAP_VSCODE").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_VSCODE to a vscode checkout");
        return;
    };
    if cfg!(debug_assertions) {
        eprintln!("note: a debug build is several times slower; the limits assume --release");
    }
    let entry: Entry = serde_json::from_str(
        r#"{ "entry": "src/vs/base/common/strings.ts#escape", "actor": "Host" }"#,
    )
    .unwrap();
    let started = std::time::Instant::now();
    let trace = analyze(&corpus, &entry, &Options::new(Tier::One, Level::Function))
        .expect("vscode analysis");
    let seconds = started.elapsed().as_secs_f64();
    let peak = peak_mb();
    eprintln!(
        "vscode cold index: {seconds:.1} s, peak {} MB, {} trace lines",
        peak.map_or("?".into(), |p| p.to_string()),
        trace.lines.len()
    );
    assert!(!trace.lines.is_empty());
    if !cfg!(debug_assertions) {
        let max_s = limit("FLOWMAP_SCALE_SECONDS", 10);
        assert!(
            seconds < max_s as f64,
            "cold index took {seconds:.1} s (limit {max_s} s)"
        );
    }
    if let Some(p) = peak {
        let max_mb = limit("FLOWMAP_SCALE_MB", 3500);
        assert!(p < max_mb, "peak memory {p} MB (limit {max_mb} MB)");
    }
}
