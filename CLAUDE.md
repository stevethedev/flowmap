# Flowmap

Flowmap reads a TypeScript/JavaScript codebase **without executing anything in it** and draws a live,
zoomable **data flow diagram** (DFD). It is not a dependency graph and not a sequence diagram.

- Top level: actors (User, Host application, Server) exchange data with the system, drawn as one box.
  Double-click opens a box: system → package → folder → file → functions and stores. Expansion is explicit only.
- Every line is one exchange, caller (asker) to callee (answerer): `Exchange {given} For {got back}`.
  Sets use braces, `∅` is nothing, `x?` is optional.
- Labels come only from names in the code. A datum keeps one name from its origin through every rename.
- Box bodies annotate: `reads {x}`, `creates {x}`, `creates {x} from {y}`, `updates {x} from {y}`, `delivers {x}`.
- Balance: Out ⊆ In ∪ Reads ∪ Creates ∪ Updates. Gaps are flagged, never filled.
- Selecting a datum highlights its whole path (lines and boxes), via lineage derived from the annotations.

## Source of truth

- `docs/analyzer-spec.md`: Rules 1–10, the trace format, acceptance checks. **Build against it, test-first.**
- `docs/design.md`: the design decisions (stack, pipeline, rendering, security, persistence).
- Live versions: [Design doc](https://claude.ai/artifact/QXuXASrbZiBDk37gQz7xHd),
  [Analyzer Spec](https://claude.ai/artifact/GywyHpqkvWhUJopZi5RGzj). If the Markdown copies are missing,
  export them from each doc's menu (Export → Markdown) into `docs/`.
- When code and spec disagree, change one of them on purpose and record it in the spec with a fixture.

## Layout

```
crates/flowmap-core   analyzer library: trace model, workspace.rs (oxc facts), flow.rs (use-case walk)
crates/flowmap-cli    `flowmap` command: analyze, check-trace, fmt-trace
fixtures/             one folder per spec fixture: src/, tsconfig.json, entry.json, expected*.trace
fixtures/PENDING      fixtures expected to fail; delete a line when its fixture passes
sidecar/              Tier 2 Node sidecar (TypeScript 7.1 API); also typechecks fixtures
scripts/              check-fixtures.mjs
```

Planned, not yet created: `crates/flowmap-app` (thin Tauri shell; ELK.js layout in a web worker, React Flow,
tauri-specta JSON IPC, SQLite cache).

## Commands

```sh
cargo test --workspace                           # unit tests + fixture harness
FLOWMAP_FIXTURE=identity/rename cargo test --test fixtures -- --nocapture
FLOWMAP_BLESS=1 cargo test --test fixtures       # rewrite goldens from analyzer output; review the diff
cargo run -p flowmap-cli -- analyze fixtures/exchanges/basic/src --entry fixtures/exchanges/basic/entry.json --tier 1
(cd sidecar && npm ci --ignore-scripts) && node scripts/check-fixtures.mjs   # fixtures typecheck with TS 7.1
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
```

## Decisions

- Languages: TypeScript/JavaScript first. Rust core + CLI + thin Tauri shell.
- Tier 1: oxc (`oxc_parser`, `oxc_semantic`, `oxc_resolver`), per-file facts.
- Tier 2: Node sidecar on the TypeScript 7.1 API (`typescript/sync`), queried by file + position in batches.
  The spike resolved callback props, dynamic imports and unwritten types; project open ≈ 0.8 s on excalidraw.
- Pipeline: 1 per-file facts → 2 sidecar resolution → 3 framework rules (React) → 4 function summaries →
  5 use-case slicing → 6 exchanges, identity, annotations, balance.
- Closed boxes are computed from the function-level trace, never re-analyzed. Incremental result must equal a full rebuild.
- Config: `.flowmap/` TOML at repo root (sorted keys, one entry per line).
- Test corpus: excalidraw @ `4372494d` (acceptance: Export as PNG), then hono, cal.com, express, vscode.

## Security rules (the analyzed repo is untrusted)

- Never execute repo content: no configs, plugins, package scripts, git hooks or git config. Never spawn `git`; use gix read-only.
- All reads and writes go through a workspace-scoped filesystem (cap-std). Never write through symlinks: temp file + atomic rename.
- 1 MB per-file cap. IPC takes node IDs, never paths. Strict CSP; Markdown rendered without raw HTML; escape every export.
- The sidecar ignores tsconfig plugins and never installs dependencies. Install JS tooling with `--ignore-scripts`.

## Build order

1. Scaffold, CI on three platforms, cargo-deny. **Done.**
2. Fixture harness: typecheck, canonical trace, diff, bless, two tiers, PENDING list. **Done.**
3. Tier 1 oxc facts, then Rules 1, 2, 4 → `exchanges/basic`, `identity/rename`, `annotations/projections` pass. **Done.**
   Known follow-up for Rule 7: in `react/callback-prop`, `part item of sorted` should be `tier2:` (in Tier 1, `item` crosses no exchange).
4. Rules 3 and 5 (stores, mutation through callees). **Done.**
5. Tier 2 sidecar, then Rules 6 and 7. Settle open question 5 (oxc byte offsets vs TypeScript positions).
6. Rules 8–10 (slicing, gaps, closed boxes).
7. Acceptance on excalidraw: run the three checks, review differences from the prototype, then bless the full trace.

## Working style

- Test-first: a rule lands with its fixture passing and its line removed from `fixtures/PENDING`.
- Goldens are canonical; `flowmap fmt-trace <file>` prints the canonical form.
- Keep dependencies few; every new crate must pass `cargo deny check`.
