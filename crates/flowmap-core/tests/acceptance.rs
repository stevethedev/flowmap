//! Acceptance runs on real codebases (spec: Acceptance).
//!
//! Each `fixtures/acceptance/<name>/` holds an `entry.json` and a `checks.txt`. The corpus
//! is not vendored: set `FLOWMAP_EXCALIDRAW` to a checkout of excalidraw (commit 4372494d,
//! dependencies installed with `pnpm install --ignore-scripts`). Unset, the test skips.

#![expect(clippy::expect_used, reason = "test helpers fail the test the same way the tests do")]

use flowmap_core::{Entry, Level, Options, Tier, Trace, analyze};
use std::fs;
use std::path::{Path, PathBuf};

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/acceptance")
}

fn tsc() -> Option<PathBuf> {
    flowmap_core::tsgo::dev_binary(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

/// The trace's lines as text, tier prefixes removed.
fn facts(trace: &Trace) -> Vec<String> {
    trace.lines.iter().map(|l| l.fact.clone()).collect()
}

/// Box ids named by a fact: the endpoints of an exchange, or the subject of any other line.
fn boxes(fact: &str) -> Vec<&str> {
    let head = fact.split(" : ").next().unwrap_or("");
    let head = head.split_once(' ').map_or("", |(_, rest)| rest);
    head.split(" -> ").collect()
}

/// Runs the checks of one `[tier]` section; returns the failures.
fn check(trace: &Trace, checks: &[&str]) -> Vec<String> {
    let facts = facts(trace);
    let mut fails = Vec::new();
    for c in checks {
        let (op, arg) = c.split_once(' ').unwrap_or((c, ""));
        let ok = match op {
            "line" => facts.iter().any(|f| f == arg),
            "starts" => facts.iter().any(|f| f.starts_with(arg)),
            "no-line" => !facts.iter().any(|f| f == arg),
            "edge" => {
                let edge: [&str; 2] = arg.split_once(" -> ").expect("edge <from> -> <to>").into();
                facts.iter().any(|f| f.starts_with("exchange ") && boxes(f) == edge)
            }
            "forbid" => {
                let hits: Vec<&String> = facts.iter().filter(|f| boxes(f).iter().any(|b| b.contains(arg))).collect();
                for h in &hits {
                    fails.push(format!("forbidden box {arg}: {h}"));
                }
                continue;
            }
            "gaps-only" => {
                // `gaps-only none`: no gap at all.
                let allowed: Vec<(&str, &str)> =
                    arg.split(", ").filter(|a| *a != "none").map(|a| a.split_once(' ').expect("gaps-only <kind> <file:line>")).collect();
                for f in facts.iter().filter(|f| f.starts_with("gap ")) {
                    let (head, rest) = f.split_once(" : ").unwrap_or((f, ""));
                    let gap_box = head.strip_prefix("gap ").unwrap_or(head);
                    // `<kind> <file:line>`, or `unbalanced <box>` for that box's balance gap.
                    let ok = allowed
                        .iter()
                        .any(|(kind, at)| rest.starts_with(&format!("{kind} ")) && (rest.split(' ').any(|w| w == *at) || gap_box == *at));
                    if !ok {
                        fails.push(format!("unexpected gap: {f}"));
                    }
                }
                continue;
            }
            _ => {
                fails.push(format!("unknown check: {c}"));
                continue;
            }
        };
        if !ok {
            fails.push(format!("missing: {c}"));
        }
    }
    fails
}

fn sections(text: &str) -> Vec<(Tier, Vec<&str>)> {
    let mut out: Vec<(Tier, Vec<&str>)> = Vec::new();
    for l in text.lines().map(str::trim) {
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        match l {
            "[tier1]" => out.push((Tier::One, Vec::new())),
            "[tier2]" => out.push((Tier::Two, Vec::new())),
            _ => out.last_mut().expect("check before a [tier] header").1.push(l),
        }
    }
    out
}

#[test]
fn excalidraw_export_png() {
    let Some(corpus) = std::env::var_os("FLOWMAP_EXCALIDRAW").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_EXCALIDRAW to an excalidraw checkout");
        return;
    };
    let dir = fixtures_root().join("excalidraw-export-png");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let text = fs::read_to_string(dir.join("checks.txt")).unwrap();
    let src = corpus.join("packages/excalidraw");
    let mut fails = Vec::new();
    for (tier, checks) in sections(&text) {
        let mut opts = Options::new(tier, Level::Function);
        if tier == Tier::Two {
            opts.tsconfig = Some(corpus.join("tsconfig.json"));
            opts.tsc = Some(tsc().expect("Tier 2 needs sidecar/node_modules (npm ci --ignore-scripts)"));
        }
        let trace = analyze(&src, &entry, &opts).unwrap_or_else(|e| panic!("{tier:?}: {e}"));
        for f in check(&trace, &checks) {
            fails.push(format!("{tier:?} {f}"));
        }
    }
    assert!(fails.is_empty(), "acceptance failed:\n{}", fails.join("\n"));
}

/// Re-analysis with the compiler kept and told one file changed gives the same trace, and
/// says how long it took (design: Performance targets, save to redraw under 500 ms).
#[test]
fn excalidraw_with_a_kept_compiler() {
    let Some(corpus) = std::env::var_os("FLOWMAP_EXCALIDRAW").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_EXCALIDRAW to an excalidraw checkout");
        return;
    };
    let dir = fixtures_root().join("excalidraw-export-png");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let src = corpus.join("packages/excalidraw");
    let opts = Options {
        tsconfig: Some(corpus.join("tsconfig.json")),
        tsc: Some(tsc().expect("Tier 2 needs sidecar/node_modules")),
        ..Options::new(Tier::Two, Level::Function)
    };
    let fresh = analyze(&src, &entry, &opts).unwrap();
    let mut kept = flowmap_core::open_tsgo(&opts).unwrap();
    flowmap_core::analyze_with(&src, &entry, &opts, Some(&mut kept)).unwrap();
    let started = std::time::Instant::now();
    let changes =
        flowmap_core::tsgo::FileChanges { changed: vec![fs::canonicalize(src.join("data/index.ts")).unwrap()], ..Default::default() };
    kept.update(&changes).unwrap();
    let again = flowmap_core::analyze_with(&src, &entry, &opts, Some(&mut kept)).unwrap().trace_at(Level::Function);
    eprintln!("re-analysis with a kept compiler: {} ms", started.elapsed().as_millis());
    assert_eq!(again.to_string(), fresh.to_string());
}

/// hono's `app.fetch` (spec: Acceptance: hono app.fetch). Set `FLOWMAP_HONO` to a checkout of
/// hono at f2d1868 with its dependencies installed.
#[test]
fn hono_fetch() {
    let Some(corpus) = std::env::var_os("FLOWMAP_HONO").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_HONO to a hono checkout");
        return;
    };
    let dir = fixtures_root().join("hono-fetch");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let text = fs::read_to_string(dir.join("checks.txt")).unwrap();
    let src = corpus.join("src");
    let mut fails = Vec::new();
    for (tier, checks) in sections(&text) {
        let mut opts = Options::new(tier, Level::Function);
        if tier == Tier::Two {
            opts.tsconfig = Some(corpus.join("tsconfig.build.json"));
            opts.tsc = Some(tsc().expect("Tier 2 needs sidecar/node_modules (npm ci --ignore-scripts)"));
        }
        let trace = analyze(&src, &entry, &opts).unwrap_or_else(|e| panic!("{tier:?}: {e}"));
        for f in check(&trace, &checks) {
            fails.push(format!("{tier:?} {f}"));
        }
    }
    assert!(fails.is_empty(), "acceptance failed:\n{}", fails.join("\n"));
}

/// express's `res.json` (spec: Acceptance: express res.json). Set `FLOWMAP_EXPRESS` to a
/// checkout of express at 43fca52. Plain JavaScript: Tier 1 only.
#[test]
fn express_res_json() {
    let Some(corpus) = std::env::var_os("FLOWMAP_EXPRESS").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_EXPRESS to an express checkout");
        return;
    };
    let dir = fixtures_root().join("express-json");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let text = fs::read_to_string(dir.join("checks.txt")).unwrap();
    let mut fails = Vec::new();
    for (tier, checks) in sections(&text) {
        let opts = Options::new(tier, Level::Function);
        let trace = analyze(&corpus.join("lib"), &entry, &opts).unwrap_or_else(|e| panic!("{tier:?}: {e}"));
        for f in check(&trace, &checks) {
            fails.push(format!("{tier:?} {f}"));
        }
    }
    assert!(fails.is_empty(), "acceptance failed:\n{}", fails.join("\n"));
}

/// cal.com's `reserveSlot` (spec: Acceptance: cal.com reserveSlot). Set `FLOWMAP_CALCOM` to a
/// checkout of cal.com at ae027bb. Tier 1, from the repository root, with the fixture's
/// catalog.toml as the project's own.
#[test]
fn calcom_reserve_slot() {
    let Some(corpus) = std::env::var_os("FLOWMAP_CALCOM").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_CALCOM to a cal.com checkout");
        return;
    };
    let dir = fixtures_root().join("calcom-reserve-slot");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let text = fs::read_to_string(dir.join("checks.txt")).unwrap();
    let own = fs::read_to_string(dir.join("catalog.toml")).unwrap();
    let catalog = flowmap_core::builtin_catalog().with(flowmap_core::catalog::Catalog::parse(&own).unwrap());
    let mut fails = Vec::new();
    for (tier, checks) in sections(&text) {
        let opts = Options { catalog: catalog.clone(), ..Options::new(tier, Level::Function) };
        let started = std::time::Instant::now();
        let trace = analyze(&corpus, &entry, &opts).unwrap_or_else(|e| panic!("{tier:?}: {e}"));
        eprintln!("cal.com reserveSlot, {tier:?}: {} ms", started.elapsed().as_millis());
        for f in check(&trace, &checks) {
            fails.push(format!("{tier:?} {f}"));
        }
    }
    assert!(fails.is_empty(), "acceptance failed:\n{}", fails.join("\n"));
}

/// Hedge's `hedge build` (spec: Acceptance: hedge build). Set `FLOWMAP_HEDGE` to a checkout of
/// hedge at 8ebde9f. Tier 1, from the repository root. A compiler's call graph is where walking
/// once per call path grows exponentially, so the run must also finish within
/// `FLOWMAP_HEDGE_SECONDS` (default 60; release build).
#[test]
fn hedge_build() {
    let Some(corpus) = std::env::var_os("FLOWMAP_HEDGE").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_HEDGE to a hedge checkout");
        return;
    };
    let limit: u64 = std::env::var("FLOWMAP_HEDGE_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let dir = fixtures_root().join("hedge-build");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let text = fs::read_to_string(dir.join("checks.txt")).unwrap();
    let mut fails = Vec::new();
    for (tier, checks) in sections(&text) {
        let started = std::time::Instant::now();
        let trace = analyze(&corpus, &entry, &Options::new(tier, Level::Function)).unwrap_or_else(|e| panic!("{tier:?}: {e}"));
        let took = started.elapsed();
        eprintln!("hedge build, {tier:?}: {} ms", took.as_millis());
        if took.as_secs() > limit {
            fails.push(format!("{tier:?} took {} s, over {limit} s", took.as_secs()));
        }
        for f in check(&trace, &checks) {
            fails.push(format!("{tier:?} {f}"));
        }
    }
    assert!(fails.is_empty(), "acceptance failed:\n{}", fails.join("\n"));
}

/// Flowmap's own `flowmap` command, read by the Rust frontend (spec: Acceptance: flowmap). Set `FLOWMAP_SELF`
/// to a checkout of Flowmap at d3ab621. Tier 1, from the repository root; the run must also finish within
/// `FLOWMAP_SELF_SECONDS` (default 2; release build).
#[test]
fn flowmap_analyze() {
    let Some(corpus) = std::env::var_os("FLOWMAP_SELF").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_SELF to a Flowmap checkout");
        return;
    };
    let limit: f64 = std::env::var("FLOWMAP_SELF_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(2.0);
    let dir = fixtures_root().join("flowmap-analyze");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let text = fs::read_to_string(dir.join("checks.txt")).unwrap();
    let mut fails = Vec::new();
    for (tier, checks) in sections(&text) {
        let started = std::time::Instant::now();
        let trace = analyze(&corpus, &entry, &Options::new(tier, Level::Function)).unwrap_or_else(|e| panic!("{tier:?}: {e}"));
        let took = started.elapsed();
        eprintln!("flowmap analyze, {tier:?}: {} ms", took.as_millis());
        if took.as_secs_f64() > limit {
            fails.push(format!("{tier:?} took {:.2} s, over {limit} s", took.as_secs_f64()));
        }
        for f in check(&trace, &checks) {
            fails.push(format!("{tier:?} {f}"));
        }
    }
    assert!(fails.is_empty(), "acceptance failed:\n{}", fails.join("\n"));
}

/// Lobsters' story submission, read by the Ruby frontend (spec: Acceptance: Lobsters submit story). Set
/// `FLOWMAP_LOBSTERS` to a checkout of lobsters/lobsters at 063b69dc. Tier 1, from the repository root; the run must
/// also finish within `FLOWMAP_LOBSTERS_SECONDS` (default 2; release build).
#[test]
fn lobsters_submit_story() {
    let Some(corpus) = std::env::var_os("FLOWMAP_LOBSTERS").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_LOBSTERS to a Lobsters checkout");
        return;
    };
    let limit: f64 = std::env::var("FLOWMAP_LOBSTERS_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(2.0);
    let dir = fixtures_root().join("lobsters-submit-story");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let text = fs::read_to_string(dir.join("checks.txt")).unwrap();
    let mut fails = Vec::new();
    for (tier, checks) in sections(&text) {
        let started = std::time::Instant::now();
        let trace = analyze(&corpus, &entry, &Options::new(tier, Level::Function)).unwrap_or_else(|e| panic!("{tier:?}: {e}"));
        let took = started.elapsed();
        eprintln!("lobsters submit story, {tier:?}: {} ms", took.as_millis());
        if took.as_secs_f64() > limit {
            fails.push(format!("{tier:?} took {:.2} s, over {limit} s", took.as_secs_f64()));
        }
        for f in check(&trace, &checks) {
            fails.push(format!("{tier:?} {f}"));
        }
    }
    assert!(fails.is_empty(), "acceptance failed:\n{}", fails.join("\n"));
}

/// Every use case suggest finds in Lobsters (routes and jobs) analyzes, and the system view joins the story's jobs to
/// the use cases that run them. Same corpus as `lobsters_submit_story`.
#[test]
fn lobsters_every_suggestion() {
    use flowmap_core::system::{Case, system};
    let Some(corpus) = std::env::var_os("FLOWMAP_LOBSTERS").map(PathBuf::from) else {
        eprintln!("skipped: set FLOWMAP_LOBSTERS to a Lobsters checkout");
        return;
    };
    let found = flowmap_core::suggest::suggest(&corpus).unwrap();
    assert!(found.len() >= 180, "suggest found {} use cases", found.len());
    // `match … via:` and a path that names its controller and action (`post "/stories/fetch_url_attributes"`).
    for want in [
        "app/controllers/login_controller.rb#LoginController#set_new_password",
        "app/controllers/stories_controller.rb#StoriesController#fetch_url_attributes",
    ] {
        assert!(found.iter().any(|s| s.entry.entry == want), "suggest misses `{want}`");
    }
    let cases: Vec<_> = found.iter().map(|s| (s.entry.clone(), flowmap_core::flow::Names::default())).collect();
    let models = flowmap_core::analyze_many(&corpus, &cases, &flowmap_core::builtin_catalog()).unwrap();
    let mut fails = Vec::new();
    let mut joined = Vec::new();
    let mut hats = None;
    for (s, m) in found.iter().zip(models) {
        match m {
            Ok(m) => {
                if s.entry.entry == "app/controllers/hats_controller.rb#HatsController#index" {
                    hats = Some(m.trace_at(Level::Function).to_string());
                }
                joined.push(Case { id: s.id.clone(), title: s.title.clone(), touches: m.touches() });
            }
            Err(e) => fails.push(format!("{}: {e}", s.id)),
        }
    }
    assert!(fails.is_empty(), "use cases that do not analyze:\n{}", fails.join("\n"));
    // `HatsController#index` renders nothing itself, so Rails renders its view with the controller's instance
    // variables: the Client gets each one the action and its filters wrote.
    let hats = hats.expect("suggest finds the hats index");
    let want = "exchange actor:Client -> app/controllers/hats_controller.rb#HatsController#index : {params} -> {hat_groups, title, title_h1, traffic_bg_color, traffic_intensity, traffic_logo, user}";
    assert!(hats.lines().any(|l| l == want), "missing `{want}` in\n{hats}");
    let v = system(&joined);
    let lines: Vec<String> = v.exchanges.iter().map(|x| format!("{} -> {}", x.asker, x.answerer)).collect();
    for want in [
        "case:post-stories -> actor:Queue.create-story-card-job",
        "case:post-stories -> actor:Queue.send-webmention-job",
        "actor:Queue.create-story-card-job -> case:create-story-card-job",
        "actor:Queue.send-webmention-job -> case:send-webmention-job",
        // Saving the story runs its `after_commit`, which enqueues the job that fetches its text.
        "case:post-stories -> actor:Queue.sync-story-text-job",
        "actor:Queue.sync-story-text-job -> case:sync-story-text-job",
    ] {
        assert!(lines.iter().any(|l| l == want), "missing `{want}` in {lines:#?}");
    }
    // Each model is its own table: the story, the tags `story_params` looks up, the text the job stores.
    for want in [
        "case:post-stories -> actor:Database.Story",
        "case:post-stories -> actor:Database.Tag",
        "case:sync-story-text-job -> actor:Database.StoryText",
    ] {
        assert!(lines.iter().any(|l| l == want), "missing `{want}` in {lines:#?}");
    }
    assert!(!lines.iter().any(|l| l.ends_with("-> actor:Database")), "a Database call names no model: {lines:#?}");
}
