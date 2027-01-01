# Architecture Viewer Design Decisions

Dec 4, 2026 · @Steven Jimenez

## Overview

A local desktop app (Tauri) that derives a data flow diagram of a TypeScript/JavaScript codebase from the code itself, deterministically, with no Large Language Model (LLM).

**Primary purpose:** onboarding: understanding how the system turns what actors give it into what they get back.

**Core view:** a zoomable data flow diagram. The top level shows the actors and the system as one box; opening a box shows its parts (packages, folders, files, functions, stores). Every line is one exchange from the part that asks to the part that answers, written `Exchange {given} For {got back}`. See the [working prototype](https://claude.ai/artifact/TRDXHXhtJMZKCTRWHoKf4L) on excalidraw.

**Supporting index:** the import graph is still built, to find code and scope analysis, but it is not drawn.

## Milestone one

Milestone one is done when the analyzer reproduces the prototype's hand-built Export as PNG trace on excalidraw at commit 4372494d.

- [ ] Every exchange in the trace found, with the same `Exchange {…} For {…}` sets
- [ ] Datum identity matches: the same names through every rename
- [ ] Box annotations match: reads, creates, creates … from, updates, delivers
- [ ] Every traced function balances; gaps are flagged, never filled
- [ ] Selecting `Click` or `blob` highlights the same path as the prototype
- [ ] Cold index under 10 seconds; single-file update under 500 ms
- [ ] Incremental-equals-rebuild tests pass on fixtures and a 50-commit replay

**Non-goals:** code editing, runtime tracing or profiling, cloud sync or accounts, LLM features, network access.

**Platforms:** develop on your own OS; build and test on macOS, Windows and Linux in CI from the start. Code signing waits until distribution.

## Scope

| Decision | Choice |
| --- | --- |
| Language | TypeScript/JavaScript |
| Size | Tested at 2,000 files, architected for 20,000 |
| Boundary | Monorepo first; schema ready for multiple services |
| Primary user | Onboarding: someone learning an unfamiliar system |

To stay 20,000-ready, the first version must:

- Analyze each file independently, cached by content hash
- Derive aggregates from per-file facts, never store them as truth
- Send the UI only the visible portion of the graph

To stay multi-service-ready, the schema must use generic containers, root-qualified node IDs, and edges carrying kind, evidence and confidence.

## Data flow model

The diagram follows data flow diagram rules, with every element derived from the code.

### Elements

| Element | Found by | Drawn as |
| --- | --- | --- |
| Actor | Boundary rules: DOM events (User), public package exports (Host application), file, clipboard, socket and Firebase APIs | Black box outside the system |
| Part | Containment: system, package, folder, file, function | Box; double-click to open |
| Store | State kept between requests: component state, scene, class fields, browser storage | Open-ended box |
| Exchange | A call, or an interaction with an actor | Line from asker to answerer |

### Exchanges

- Each line is exactly one exchange, drawn from the asker (caller) to the answerer (callee): `Exchange {given} For {got back}`.
- Sets hold only data that exists in the code: argument and return values, named by datum identity, typed from annotations or the type checker.
- `∅` is nothing; `x?` marks data that may be absent (optional parameters, `| null`).
- What comes back includes products delivered to the original asker by another route (fileSave delivers the PNG to the User); the inspector marks these as delivered, not returned.
- At a closed box, each exchange crossing its edge is its own line; exchanges inside are hidden, never merged.
- One call in the code reached by several callers is one line, holding what each call gave and got, so a box's insides show once however many places use it. Path tracing still follows each caller's own data (spec: Rule 1.19).

### Datum identity

- A datum keeps one name from where it is made, through every rename, until something makes a new datum from it.
- The name comes from its origin: `exportedElements` stays `exportedElements` where a parameter calls it `elements`. The inspector shows the local name on each side.
- Different data that share a code name keep the plain name on lines; the box that makes each one says so.
- Data one expression makes in different call paths share one label unless a single line holds two of them (spec: Rule 2.12).
- A person can rename a datum in the app. The name replaces the code's on every line, so a datum keeps one name through the system, and is saved in `.flowmap/names.toml` under a box and that box's own name for it, so it holds after the code changes (spec: Rule 2.11).

### Box annotations

| Verb | Meaning | Example |
| --- | --- | --- |
| reads {x} | Taken from a store | App.onExportImage reads {appState, files, name, +2} |
| creates {x} | Made from nothing that goes in | exportToCanvas creates {canvas} |
| creates {x} from {y} | Made from other data | canvasToBlob creates {blob} from {canvas} |
| updates {x} from {y} | An existing datum changed in place | renderStaticScene updates {canvas} from {elementsForRender, appState, imageCache, +1} |
| delivers {x} | Handed to an actor | fileSave delivers {blob} |

Closed boxes trace each datum they send out back to what entered the box, so the data folder reads creates {blob} from {canvas}.

### Balance

A function balances when everything it gives is something it received, read, created or updated: Out ⊆ In ∪ Reads ∪ Creates ∪ Updates. Gaps are flagged, never filled.

### Path tracing

Selecting a datum highlights its lineage: what it is made from and what it becomes, through creates and updates inside functions and across exchanges, where what comes back is made from what was given. Lines and names carrying it turn red, those on its path turn black and bold, and everything else fades.

### Facts per file

```ts
interface FileFacts {
  fileId: NodeId;
  contentHash: string;
  functions: FunctionFacts[];
  imports: ImportFact[];   // supporting index
  exports: ExportFact[];
}
interface FunctionFacts {
  id: NodeId;
  params: { name: string; type?: TypeRef; optional: boolean }[];
  returns?: TypeRef;
  calls: CallSite[];       // callee, argument → parameter bindings, result binding
  defs: Def[];             // local → origin: parameter | call result | store read | literal | constructor
  mutations: Mutation[];   // writes into a parameter or its properties
  deliveries: Delivery[];  // data handed to an actor
}
```

Node IDs keep the `{repo}:{relativePath}#{symbolPath}` format, with git rename detection migrating overrides.

## Resolution

**Tier 1 is the default:** pure Rust, no dependencies on the user's machine, works without node\_modules installed.

- `oxc_parser` for syntax
- `oxc_semantic` for scopes and bindings within each file
- `oxc_resolver` for specifiers, tsconfig (extends, paths, project references), package.json exports and workspaces

Tier 1 resolves with certainty: imports, exports, re-exports, extends, implements, explicit type annotations, and `new Foo()`. It marks as inferred or omits: inferred types, declaration merging, global ambient types, method call targets.

**The boundary catalog** says what calls that leave the workspace mean. It is data, built in and extended by a project's `.flowmap/catalog.toml`, and nothing in it runs. Entry kinds: `[[exchange]]` (an actor answers the call: Database, OpenAI, Server), `[[sink]]` (the call delivers an argument, to its own actor or the use case's), `[[mutator]]` (methods that change their receiver), `[[callback]]` (the call runs the function it is given with a value like its receiver: Prisma's `$transaction`), `[[handler]]` (a framework will call the function it is given with parameters of known types: Fastify's route handlers get a request and a reply) and `[[fluent]]` (the method returns its receiver: `reply.code(201)`). Entries match by module and by the type the code writes, at any depth (`PrismaClient.*.*`), and a module matches its own paths.

**Tier 2 is TypeScript 7's native compiler, driven from Rust** (decided 2026-12-07). TypeScript 7.1 ships `tsc` as one native binary per platform; run as `tsc --api`, it answers checker queries over stdin/stdout (a named pipe on Windows) as MessagePack frames carrying JSON. The Rust core asks it for the type and call-signature declarations at a file position. No Node runs in the app: the Tauri bundle carries the pinned binary as a sidecar. The protocol is unversioned, so the binary and the Rust client are pinned to the same TypeScript version. Positions are UTF-16 code units, converted from oxc's UTF-8 byte offsets. Tier 2 answers what the code alone does not say: callback props with no rendering site in the use case, methods on typed receivers, and types the code does not write. Without it, analysis stays at Tier 1 and marks those calls as gaps.

### Analysis pipeline

1. **Per file (oxc, cached):** functions, call sites, argument-to-parameter and result bindings, def-use origins, store accesses, literal constants.
2. **Resolution (Tier 2):** the callee and type of every call Tier 1 cannot resolve: callback props, methods, dynamic imports.
3. **Framework rules:** unwrap `React.memo` and `forwardRef`; treat `useState`, `useMemo` and `useCallback` as transforms of their inputs; treat JSX attributes as arguments.
4. **Summaries per function:** stores it reads or writes, parameters it mutates directly or through callees, data it delivers to actors. Drawing on a canvas context, property assignment and `push` mutate; `toBlob` only reads.
5. **Use-case slicing:** start at an entry (an event handler or public export), carry constants into branches (`type: "png"` prunes the SVG and clipboard paths), keep only calls on a path to a delivery, and slice backward from the delivered datum.
6. **Exchanges and annotations:** build the exchanges, datum identity and reads, creates and updates lines from the slice, then check balance.

### Spike results (2026-12-04)

The spike analyzed the reference trace's functions in excalidraw automatically and compared them with the hand-built trace.

| Measure | Tier 1 | Tier 2 |
| --- | --- | --- |
| Calls between the trace's functions | 8 of 11 | 10 of 11; 11 with the React.memo rule |
| Argument bindings and origins | Matched | Matched |
| Types the code does not write | None | All, including the fileSave result: `FileSystemFileHandle \| null` |
| Store reads | 6 of 7 | 6 of 7; `getName()` needs a summary |

Tier 1 missed callback props, dynamic imports and a `React.memo` wrapper. Without slicing, the analysis also finds the SVG and clipboard exports, the dialog's preview rendering and about 50 store reads in `App.render`; the slicing stage exists to remove them. TypeScript 6's checker opened excalidraw in 3.5 seconds; the 7.1 release candidate took 0.8 seconds and resolved the `onExportImage` prop to App.tsx:2745 by position.

Still open: Tier 1 was simulated with TypeScript's parser, not oxc, and the position units (oxc byte offsets, TypeScript positions) must be confirmed to match.

- **Unresolved imports** appear as visible red-outlined nodes, never silently dropped.
- **Language frontend trait:** oxc sits behind a thin trait that emits FileFacts, so other languages (via tree-sitter) can be added without touching the graph or views.

## Live updates

The diagram updates on file save and after git operations, with a manual refresh button as fallback. Unsaved editor buffers are out of scope.

### Pipeline

1. **Watch:** `notify` crate with debouncer; bursts (branch switch, pull) wait for 150 ms of quiet and run as one batch with progress.
2. **Filter:** respect .gitignore plus defaults (node\_modules, dist, build, .git) via the `ignore` crate, plus user patterns from config. First version (2026-12-10): the watcher reads every \`.gitignore\` it meets (a plain file of at most 1 MB, as data) and neither watches ignored folders nor reacts to ignored files; user patterns are not in yet.
3. **Skip unchanged:** compare modification time and size; hash only if they differ.
4. **Re-extract** FileFacts for changed files.
5. **Re-resolve what's affected,** using a reverse index from specifiers to importers:
   - Changed file: its own imports
   - Created file: importers with unresolved imports that might now match
   - Deleted or renamed file: its importers; overrides migrate
   - tsconfig.json or package.json changed: clear resolver cache, re-resolve all
6. **Update aggregates** by subtracting the old file's contributions and adding the new ones.
7. **Send a delta** to the UI; existing nodes keep their positions.

Startup starts the compiler on its own thread while the sources load and parse; the app keeps that compiler between saves. Changed 2026-12-09 from a parallel parse with `rayon` and a persisted fact cache: oxc's trees live in single-threaded arenas and the walk reads them directly, so a cache could not skip parsing, and parsing excalidraw (about 65 ms) already hides inside the compiler's start (about 1 s). Revisit if a corpus makes parsing the long pole.

### Targets

| Metric | Target |
| --- | --- |
| Single-file change, save to redraw | Under 500 ms |
| Cold index, 2,000 files | Under 10 seconds |

Changed nodes and edges get a subtle pulse that fades after a few seconds (first version 2026-12-09: new or re-annotated boxes and new or changed exchanges, red, 3.5 s; a still outline with reduced motion). Tests are shown by default and filterable.

Opening a project watches each of its source folders, added in one batch: on macOS each single watch restarts the FSEvents stream with every folder so far, which took seconds on a private monorepo’s 457 folders. The analyzer and its dependencies build optimized in development builds too (`tauri dev`), since unoptimized analysis is about five times slower (3.2 s against 0.7 s on a private monorepo).

## Process split

Rust owns the truth; the webview owns presentation. All analysis lives in a standalone core crate with no Tauri dependency.

*Diagram: One Rust core feeds both the desktop app and the CLI (system architecture · core crate, webview, CLI)*

Core crate (Rust)\
Webview\
Tauri commands + channels\
Repo files · TS, JS, tsconfig\
.archview config · groups, notes, views\
Watcher · notify, ignore\
Parser + resolver · oxc\
Fact cache · SQLite, per file\
Graph + views · aggregation, query\
ELK.js worker · layout\
React Flow · renders the view\
CLI · index, export\
Exports · Mermaid, SVG, JSON

Files flow through the core crate into the graph; the webview and the CLI are both thin consumers of it.

| Part | Owns |
| --- | --- |
| Core crate (Rust) | Facade (flowmap-core): picks each use case’s language and dispatches analysis, suggest, check and the watcher’s filters to it |
| Model crate (Rust) | flowmap-model: the Model an analysis reports, trace, view query, exports, comparison, system view, catalog types, and the Language and Session interface. No parser |
| TypeScript frontend (Rust) | flowmap-lang-ts: oxc parser and resolver, the analysis pipeline, use-case suggestions and checks, the kept tsc session. The only crate that may depend on oxc |
| Type checker (native `tsc --api`) | TypeScript 7.1 API: symbols, types and resolved signatures by file and position, in batches |
| Command-Line Interface (CLI) | `index` and `export` on the same core, for Continuous Integration (CI) and testing |
| Tauri shell | Thin wrapper exposing the core to the webview; bundles the pinned native `tsc` binary as a Tauri sidecar (`externalBin`) |
| Webview | View state (open boxes, camera, selection, traced datum), rendering |
| Web worker | ELK.js layered layout with nested boxes |

### Languages

Analysis sits behind a language interface, so a second language plugs in without touching views, exports, storage or the webview. A frontend implements `Language` (in `flowmap-model`) and reports a `Model`; everything drawn from that Model is the same for every language.

- **What a language does:** `id`, which files it reads (`keeps`), which folders it enters and watches, `analyze`, `analyze_each` for many use cases at once, `suggest` and `check`. A Tier 2 helper kept between analyses is a `Session` (`apply` the changed files, `needs_restart` when a config changes); TypeScript’s is the native tsc.
- **One language per use case:** the entry’s `language` (in `use-cases.toml` or `entry.json`) when set, else the language that reads the entry file as source. Neither finds one → the use case reports `NoLanguage`, and Upkeep lists it as needing attention.
- **Joining:** use cases in different languages join in the system view by queue, as they do today. Suggestion ids are unique across languages: a repeat takes the next free number.
- **Catalogs:** each language ships its built-in catalog (`Language::builtin_catalog`); the facade joins them in the languages’ order, and a project’s `.flowmap/catalog.toml` is added to all of them. A module names one language’s library, so each walk meets only its own entries.
- **Rust:** `flowmap-lang-rust` is the second language, after TypeScript in `Languages::default`. It parses with syn, reads crates from `Cargo.toml` (members, package names with `-` as `_`) and module trees from `mod` items, and walks Rules 1–6 (spec: Rust frontend). Its catalog (`flowmap-lang-rust/src/catalog.toml`) keys entries by crate, then the path dotted (`fs.File.write_all`) or a macro’s name with `!` (`println!`). It reads `.rs` files, watches those and `Cargo.toml`, and skips `target`.
- **Rust is Tier 1 only:** a Tier 2 for Rust would be rust-analyzer, which needs `cargo metadata` and, to resolve much, build scripts and proc macros: code from the analyzed repo. Nothing in it runs, and macros are never expanded; calls through trait objects, `impl Trait` or type parameters are `dynamic-dispatch` gaps.
- **Fixtures:** a Rust fixture is a crate (`fixtures/rust/<rule>/<name>/`, `Cargo.toml` beside `entry.json`). A test compiles each with rustc against stubs in `fixtures/_stubs/rust/`; these are Flowmap’s own files. The acceptance corpus is Flowmap itself (spec: Acceptance: flowmap analyze).
- **Boundary:** `cargo deny` bans the oxc parser and AST crates outside `flowmap-lang-ts`, so a parser cannot leak into the model or the app.
- **Proof:** `flowmap-lang-toy`, a test-only language for `.toy` files, analyzes beside TypeScript in `crates/flowmap-core/tests/languages.rs`, including a TypeScript producer and a toy consumer joined on one queue.
- **Later:** join HTTP routes across languages in the system view (a client’s `fetch("/api/x")` matched to the server use case whose route site is `/api/x`), as queues are joined.

The watcher skips a folder only when every language skips it, since one language’s dependency folder may hold another’s sources, and watches a file that any language reads.

### Inter-Process Communication (IPC)

- **Commands** for view queries: `get_view(expanded_ids) → VisibleGraph`
- **Channels** (Tauri 2 streaming) for pushed deltas
- **JSON** payloads; binary only if profiling demands it
- **ts-rs** generates TypeScript types from the Rust structs, so both sides stay in sync; a test fails when the generated file is stale. Changed 2026-12-08 from tauri-specta, which is still a release candidate; the few commands are wrapped by hand.
- **First version (2026-12-08):** commands `startup`, `open_project`, `analyze`, `toggle` and `datum_path`, all taking use-case and box ids. A view is the trace written for one set of open boxes: the core keeps the analysis, and opening a box re-writes the trace with that box open; it never re-analyzes. Use cases come from `.flowmap/use-cases.toml`, and every path in it must stay inside the project. The folder picker runs in Rust, so the webview has no dialog or file permission.

### Concurrency

Analysis runs on background threads. Each change batch gets a generation number; stale work is discarded when newer changes arrive.

## Rendering

React Flow (xyflow) renders the diagram, behind an interface so a Canvas renderer can replace it later. The visible budget is 300 nodes and about 1,000 edges, adjustable in settings.

While a datum is traced, the inspector offers Rename: the new name shows on every line at once, and "Use the code's name" gives the old one back.

### Expansion

- **Explicit only:** double-click, Enter, or the Open button opens a box; zooming only scales the view.
- **Single-child chains:** opening a box also opens any chain of boxes that each hold one box.
- **No merging:** each exchange crossing a closed box's edge is its own line.
- **Breadcrumb bar** shows the open path, e.g. Excalidraw › @excalidraw/excalidraw › components.

### Visual encoding

| Element | Encoding |
| --- | --- |
| Actor | Black box |
| Part | Box with its function count; open parts show their contents |
| Function | Rounded box listing reads, creates, updates, delivers |
| Store | Open-ended box |
| Exchange | One line per asker and answerer; its card has a row per exchange, `Exchange {…} For {…}` |
| Conditional exchange or function | Dashed |
| Selected datum's path | Blue lines and chips carry it; boxes on its path keep full ink; the rest fades (red is for problems only) |

### Visual design

The webview should feel like a precise instrument: colour and shape say what a box is, a small set of state colours say what is happening, and the data stays plain ink. Agreed 2026-12-11.

#### Colour and shape

Colour comes in three layers, and shape always carries kind too, so colour is never the only cue.

- **Kind:** teal for processes (functions, use cases), plum for stores, indigo-slate for actors; containers are neutral, stepped by depth.
- **State:** blue for selection and a traced datum; red for problems only (gaps, errors); green and amber when comparing commits; the change pulse is a blue halo.
- **Data:** plain ink, no hue of its own.

| Kind | Shape | Glyph |
| --- | --- | --- |
| Function | Rounded rectangle with a teal title band | none |
| Use case | Stadium | none |
| Store | Open on the right, with a left compartment | in the compartment |
| Actor | Solid indigo-slate square with an offset second edge | by role: User person, Host window, Client browser, Server rack, Database cylinder (matched on the name before "."), Queue stacked bars, anything else a cloud with a plug |
| Folder | Tab | folder |
| File | Folded corner | file |
| System | Heavier border | none |
| Open container | Quiet frame with a title tab | its kind's |

Glyphs are hidden from screen readers; a box is announced as its kind and label ("store Workspace.busy").

#### Cards, zoom and motion

Lines stay neutral; a line flows (moving dashes) only while it is traced, selected or hovered, and its arrowhead takes the state colour. With reduced motion the flow is a static blue.

Each card row reads `Exchange {given} For {got back}`: the data are mono chips that trace the datum on click, `Exchange` and `For` are small muted keywords, "when" is muted italic with a dashed mark at the row's left, and `∅` is a faint glyph. `cardSize` follows the card's measured font, and the ELK layout tests guard overlaps.

| Level | Zoom | Shows |
| --- | --- | --- |
| Overview | below 0.45 | glyph and title; a red corner marker for gaps; a count pill per card; a minimap on large views |
| Reading | 0.45 to 0.9 | data chips only; "when" as an icon |
| Detail | above 0.9 | everything |

The layout never changes with zoom, levels cross-fade, and selected or traced items always show Detail.

- **Hover focus:** after 150 ms on a box, its lines and neighbours stay and the rest dims to about 35%; hovering a card row highlights its line.
- **Open and close:** boxes glide for about 220 ms, lines fade out and back, and the camera moves in the same window.
- **Budget:** transitions take 250 ms or less, except the flow, the 3.5 s change halo and the zoom cross-fade. Reduced motion snaps everything.

#### Chrome, type and accessibility

One 48 px toolbar holds everything: the mark, a project › use case picker, search in the centre (⌘K, `/`), then the Diagram/Outline switch, Compare, a Diagnostics icon with a gap badge, an Export menu, and a `⋯` menu with Open folder and Find use cases. A status strip at the canvas's bottom left keeps the live regions; the canvas has a dot grid and zoom controls (−, +, fit, %); the side panel is resizable and collapsible, headed by the kind's glyph and band.

Type uses system fonts (no webfont, so the CSP stays strict and the first frame has text): mono for data, sans for everything else, tabular figures wherever numbers line up.

| Token | Size / line | Used for |
| --- | --- | --- |
| `--t-xs` | 11 / 14 | card keywords, "when", badges, status strip |
| `--t-sm` | 12 / 16 | data chips, box annotations, side-panel body |
| `--t-md` | 13 / 18 | box titles, toolbar, inputs |
| `--t-lg` | 15 / 20 | side-panel heading, open-container tabs |
| `--t-xl` | 20 / 26 | empty states and the start screen |

Weights are 400 for body, 500 for box titles and the active control, 600 for the side-panel heading and actor labels. Long titles end in an ellipsis; the full name is in the tooltip and the accessible name.

- **Contrast:** a vitest test reads `tokens.css` and fails below 4.5:1 for text or 3:1 for edges and state marks, in both themes.
- **Not colour alone:** selection adds a thicker offset outline and a corner tick (plum stores and blue selection converge under protanopia); red always comes with text, a marker or the `!` badge.
- **Dark theme:** designed on its own: deep kind tints with lighter accent edges, a lighter indigo-slate, grid and dimming tuned for it.
- **Kept:** the focus ring, reduced motion, and the Outline view as the full keyboard and screen-reader route.

#### Rollout

Six PRs, each leaving the app working, in this order:

1. **Tokens and contrast:** kind and state colours, both themes, the type scale and weights; existing styles moved onto them. Guarded by the contrast test.
2. **Shapes and glyphs:** the kind shapes, actor glyphs, title bands, `leafSize`. Guarded by the ELK layout tests and a glyph-mapping test; checked once in the Tauri window (WebKit).
3. **Cards and chips:** chips that trace, keywords, the "when" mark, `cardSize`, and the SVG export to match. Guarded by the card-overlap tests and a chip-click test.
4. **Chrome:** toolbar, menus, status strip, grid, zoom controls, side panel. Guarded by component tests for the menus and keys.
5. **Semantic zoom:** the three levels, count pill, gap marker, minimap. Guarded by a test of the level function and its overrides.
6. **Motion and hover:** hover focus, row highlight, the glide, the flow, the halo. Guarded by tests of the dimming set and reduced motion.

Shapes and cards both change ELK sizes, so they land apart; chrome is independent and can move earlier.

## System view

One diagram per use case shows how data moves inside it; the system view shows how use cases meet. "System: all use cases", first in the use-case picker, draws every use case as one box and the actors they share, with each line saying what that use case gives the actor and gets back. Opening a use case's box opens its own diagram.

- Each use case is analyzed on its own, at Tier 1, and the view joins its exchanges with actors (`Model::touches`, `flowmap_core::system`). A use case that fails to analyze shows with no lines rather than stopping the view.
- A Prisma model is its own actor, `Database: orderReview`, so a table one use case writes and another reads is where they meet. Raw SQL stays with `Database`. So is a Rails model: an Active Record call names the class it is made on (`Story.where`, `story.save`, `update` in a model's own method) as the exchange's `model`, `Database.Story`. Only these and named queues get a box each: a name the walk found for another actor's receiver (a client passed in as `clients.crm`) stays with that one actor.
- Labels are each use case's own, so the view does not trace a datum across use cases; tracing works inside a use case.
- Queues are named, so a use case that adds a job connects to the stage that runs it. A stage's queue is its class's `name`: a string, a constant its file declares, or an enum member such as `QueueName.OrderScoring`, read as text. A job's queue is the name the queue client was read by, followed through parameters and fields: `fastify.queues.orderCrmSync`, kept in `#deliveryQueue`, is `order-crm-sync`. Without one, the local's or field's own name stands in (`emailUnsubscribeQueue`, `#retryQueue`). Names compare in kebab case, without a trailing `queue`, and a producer's name may be the end of a stage's (`email-unsubscribe`, `order-email-unsubscribe`) when only one stage matches. On the private monorepo’s 161 suggested use cases: 44 of 49 stages are named, and 15 of the 19 queues jobs are added to by name reach their stage, 21 connections.
- Stage events chain the stages. Wiring code hands a finished stage's work on in `worker.on("<stage>:completed", handler)`; each such registration is its own Queue use case (Rule 6.14), consuming `<stage>`, and its `context.dispatch(QueueName.X, job)` produces X. The user's catalog declares `dispatch` as a sink by method name with its queue in argument 0. On the private monorepo’s 215 suggested use cases (161 plus 54 stage events), 33 of 53 queues have both a producer and a consumer, up from 15 of 48; the import chain from AI scoring to the written summary now reads end to end. Schedules are now read too: each BullMQ repeatable job (`QueueClient.add` with `repeat` in its options) is a Scheduler use case (Rule 6.18), and with `repeat_arg = 2` on that catalog entry its 21 schedules analyze and 47 of 50 consumed queues have a producer. Still unjoined: author lookup (dispatched by a route kind computed at run time), and two others. Stage events of one worker share one setup: it runs once, collecting every event's handler, and each event runs its own on a copy, so the system view takes about 9 s on two cloud cores (17 s when each event ran `main` up to its `.on`); the app caches it.
- `flowmap system <src> --entry a.json --entry b.json` prints the same view as text.

On the private monorepo’s three use cases, the decision route and CRM delivery meet at `orderReview` and `featureFlag` and at the Queue; order scoring and CRM delivery share OpenAI.

## Search

A large use case hides most of its functions inside closed folders and files. The search box in the second bar (`/` or Ctrl/Cmd+F) finds a box or a datum by name in the whole use case, closed boxes included, and jumps to it: it opens the box's containers and nothing else, centres the box at no more than 1.1× so its text stays the size it was drawn, and selects it. A datum is shown in the box that makes it, or else the first box of the code that passes it on, and its path is traced.

- Matches ignore case and rank: the whole name, then a name that starts with the query, then one that holds it, then a match in the box's path or in a name the code gives the datum (`id in SaveDecision.control`). A function also matches by its method name, so `control` finds `SubmitReviewDecisionController.control` first.
- Arrow keys move through the results, Enter jumps, Escape clears. Each result names its kind (fn, file, folder, store, data) and where it is.
- In the system view every box is already on screen, so the webview searches its own boxes; in a use case, Rust searches the model (`search`, `reveal`), because the webview never holds the boxes inside closed ones.
- The CLI has the same: `flowmap analyze … --search <query>` prints the results and `--reveal <box>` prints the view with that box's containers open.

## Comparing commits

"Compare with" in the second bar lists the folder's commits, newest first from the one checked out, and marks how the use case on screen differs from the chosen one, for the same open boxes. A new box or line is outlined green and badged *new*; a changed one amber, a changed line also saying what it was; a closed box whose own lines are unchanged but with something different inside it is badged *changed inside*, so opening it is worth it. What is gone cannot be drawn on today's diagram, so the side panel lists it with the counts.

- **Reading an earlier commit runs nothing.** Flowmap reads the commit's objects itself (the `gix` library), with no configuration from the system, the user or the environment, so no hook, filter, credential helper or other program the repository names ever runs. It keeps the same files the folder walk keeps: sources and `package.json`, nothing in `node_modules` or dot folders, nothing over 1 MB, no links. The app asks only for commit ids, never names the repository could define.
- **Both sides at Tier 1.** No compiler reads an earlier commit, so the comparison is between Tier 1 analyses; when the diagram on screen is at Tier 2, a Tier 1 analysis of now is made for the comparison, so the differences are in the code, not in how far each side was resolved.
- **Matching.** Data compare by name without their number (`config#2` is `config`), since numbers shift when a namesake comes or goes. Exchanges are matched between the same two boxes: the same data both ways is unchanged, a pair left on both sides is a change, the rest were added or removed. A box is changed when its annotations or gaps differ; a closed box is changed inside when the comparison with every box open finds a difference within it.
- **When the use case did not exist.** If the entry or its site is missing at that commit, the comparison says the use case cannot be read there and turns off.
- **CLI.** `flowmap commits <src>` lists them; `flowmap compare <src> --entry <entry.json> --rev <commit> [--open|--reveal …] [--json]` prints a line per difference (`+` new, `-` gone, `~` changed, `*` changed inside).

## Jumping to the code

Selecting a box or a line shows, under "In the code", where it is: a function where it starts, a store where its name is first written, a file at its top; a line, each call it stands for (several when it folds calls from inside a closed box, sorted by file and line). Clicking one opens it in the chosen editor at that line.

- **Where.** Each exchange the analysis makes remembers the call it was made in; a box remembers where its function is defined. Both are `file:line` within the use case's source folder.
- **Safe to open.** The webview names a box, or the two boxes of a line, and which place; never a path. The app finds the place again from the analysis, checks that it is a file inside the source folder reached through no link and with no `..`, and hands the editor's URL (or, for the default app, the path) to the system's opener as one argument, never through a shell.
- **Editors.** VS Code, Cursor, IntelliJ IDEA, WebStorm, Zed or the file's default app, by their URL schemes (`vscode://file/…:12`, `idea://open?file=…&line=12`). The choice sits beside the places and is kept in the personal store.

## Teaching Flowmap

The app finds what Flowmap cannot follow and lets the user teach it in place, without editing TOML: catalog entries from the calls it skipped, and use cases from detectors, search or a box. Every change is previewed before it is written, and everything written is data in `.flowmap/`, never code. Order of work: dead ends inside a diagram first, then cold start, then upkeep.

### Unknown outside calls

A method call into a package outside the workspace that no catalog entry covers ends as an unknown value with no gap, so the diagram silently lacks an actor. The analyzer reports these calls as their own output, not as gaps: most are pure helpers (`clsx`, `zod.parse`), and counting them would bury real gaps and break `gaps-only none`.

A call through an interface in the project that nothing implements is listed the same way: a package's seam to an outside service, such as `providers.crm.createDeal` with `CrmApi` an interface. It is named by package and type, as the catalog names it (`@acme/crm` `Providers.crm.*`). The interface must declare the method, so string methods on a project type's fields are not listed. Calls through named and default imports count, and so do tagged templates; a default import is named as require is (rest-api get). Calls into workspace specifiers, and calls a callback entry already covers, are not listed.

- Grouped by package and function, with call sites and how many use cases each touches; ranked by use cases, so one decision fixes every site.
- Each carries its candidate catalog keys, narrowest to widest (by type, such as `OpenAI.chat.completions.create`, then the package's function everywhere), as the analyzer would look them up.
- Shown as a marker on the box that makes the call and as a ranked list in Diagnostics. The CLI prints them with `flowmap unknown <src>`.
- A dismissal ("no effect that matters") is a catalog entry, so the team shares it and the call stops being listed.

### Teaching a call

The user says what the call does in plain words; the app picks the entry kind. The call's source line heads the dialog, and every field that means "which argument" (`payload`, `target_arg`, repeat\_arg, a callback, an entry point's handler and title) is chosen by clicking that argument in the code. Argument numbers stop at 65, past the most the analyzer reads.

| The user picks | Entry written |
| --- | --- |
| Sends data out to someone | `[[sink]]` with the actor named and the argument clicked, or 'Back to whoever started the use case' for a sink with no actor |
| Asks someone and gets an answer | `[[exchange]]` with the actor |
| Reads or writes a store or database | a model lookup, as for Prisma |
| Runs a function I give it | `[[callback]]` with the argument clicked |
| Returns the same object, for chaining | `[[fluent]]` |
| Registers a function that runs later: a job, a route, a schedule | `[[entry_point]]` in call form, its actor asked as "Who starts it" (Finding use cases) |
| Nothing that matters | a dismissal |

No option is pre-selected: a guessed actor would be a label the code never gave. "Advanced: TOML" shows the exact entry and accepts edits, under the same checks.

The user picks the scope from the candidate keys, each with its match count ("this package's function everywhere: 23 calls in 9 files"). Save is blocked when the entry matches nothing, or misses the call the user started from.

Before anything is written, the current use case is analyzed with the entry held in memory, and the difference is drawn with Compare's marks (green new, amber changed, a gone list) and a summary such as "+1 actor (OpenAI), +3 lines, 2 gaps closed". Other use cases show only as a count ("also affects 14 other use cases"); a full system preview is about 9 s on the private monorepo, too slow for a dialog. Saved views stop autosaving while a preview or a try is on screen, so a throwaway diagram never replaces the saved one. Search, export and Compare are off meanwhile, and Back puts back the diagram from before, even when pressed while the preview is still being drawn.

Save appends one table to `.flowmap/catalog.toml` through a temp file and rename, with a comment naming the call site, and never reformats what is there. The app reloads the catalog on save and whenever a `.flowmap/*.toml` file changes on disk. The watcher starts when the project opens, also when `.flowmap/` is gitignored, recovers once a file that did not read is fixed, and drops work for a project that is no longer open. Writers refuse a `.flowmap/` that is a link, and any file over 256 KB. Cached results (the system view, each use case's facts, health) are dropped together when the project or its catalog changes, so a late answer for an old project is never shown.

### Catalog panel

A side panel beside Diagnostics and Find use cases lists the project's catalog entries, grouped by package.

- Each row gives the effect in words ("sends to OpenAI: argument 1"), its match count and the use cases it affects. Edit reopens the teaching form; Remove is previewed too.
- Built-in entries are listed read-only, collapsed, so people can see what Flowmap already knows.
- An entry that matches 0 calls is marked stale, with an offer to remove it: the code moved on.
- A Dismissed filter shows dismissals; removing one lists its call again.
- Provenance: the Inspector marks a line or actor that exists because of an entry ("From catalog: `openai` `OpenAI.chat.completions.create`") and links to its row. Labels come only from code, so a configured fact that shapes the diagram is always shown as one.

### Finding and starting use cases

Find use cases proposes more kinds of entry, lets the user try one before adding it, and ranks the list by what each reaches.

- Detectors are catalog data: `[[entry_point]]` entries in three forms. `call` names a module, a function matched on the callee's tail (`module = "*"` matches any root), the handler and title arguments and the actor: "a call to `cron.schedule` whose argument 2 is the handler, actor Scheduler, titled from argument 1". `file` takes a `files` glob and the names a matching file really `exports` ("files matching `app/**/route.ts` exporting `GET` or `POST`, actor Client"); `jsx` takes `props` such as `on*`, for DOM events on lowercase elements.

  Built-in entries cover node-cron, node-schedule, tRPC (`*.mutation`, `*.query`, `*.subscription`), Next.js `**/app/**/route.*` and `on*` props. At a file's top level only named handlers are found, and a call an entry point names is not an unknown call. A project's jsx entry wins over the built-in on\* (its actor is kept); for call entries the built-in still matches first. A team teaches its own wrappers (`registerJob(name, fn)`) from an unknown call, which writes a `call` entry.
- Try before Add: selecting a row analyzes it in memory and shows its diagram, labelled "Preview, not saved". The preview is a throwaway Tier 1 run, like Compare's side: it starts no watcher and leaves the kept compiler alone. Rust keeps one record of the try on screen (a try generation): a try is kept only when no newer try, stop or project came since it began, its boxes open in its own tree, and a new try waits until the last one is let go.
- Organisation: rows grouped by package or folder, rows already added marked with Open instead of Add, and checkboxes to add several.
- Reach ranking: a background `analyze_many` fills each row with the actors it reaches and its size ("Database · OpenAI · 3 queues, 42 lines"), streaming in per site with a status ("Analyzing 37/215") and cancelled when the panel closes. Small flows such as `GET /health` sink but stay listed.
- Start a use case here: Start in the Inspector on a function box, which a search hit reaches through reveal, or Start here in Diagnostics beside each function an unknown call is handed. The webview sends a box ID or the call's site; Rust reads `entry` from the analysis, never a path from the webview.

  A named function is its own entry. A handler made inline gets a key site (`file:KEY`) when its call is the first with that key to be handed a function and is handed only that one, made in the call, since line sites move; otherwise a line site, and a line another start already takes is not offered. version is reserved and is never a use case's id. The user picks or types the actor, the title defaults to the function's name, and the new use case takes the source and tsconfig of the one on screen.
- The ⋯ button beside the use-case picker (a native select) renames and removes the use case on screen; after a removal the neighbouring use case opens.

### Upkeep

Broken use cases are found before they are opened, and repaired with a preview.

- When the project is read and after each update, a background check resolves every use case's `entry` and `site` (a lookup, not a walk). The toolbar says "2 use cases need attention", and the picker marks each broken one "(needs attention)". Only the newest check's answer is shown. JSX handler names count only where their component or the file's top level makes them. A key names a function only when its call is the first with that key handed any function. A key site counts as healthy only when its call is handed a function: one made there, a local bound to a function or to what a call returns, a method through this (this.handle, or this.handle.bind(this)), or a member path some file makes a function under (routes.jobs.handler).
- Repair proposes where it went, only from names in the code: the same function name in another file, the one method left in the class, the same key in another file, or the functions made in the entry. Each candidate ("`src/new/path.ts#handle`") has Preview, a throwaway try as for a suggestion, and Re-point. A repair is named by its target (use case, entry and site), not its place in the list, so a reordered list never previews one place for another. "Pick a function…" lets the user open a box and choose "Point … here" in the Inspector; Remove deletes the use case.
- A line-site entry whose call has a key gets a one-time offer to switch to that key site ("Make this survive edits above it?"), showing the `site` line before and after, with Switch and Keep the line. Keep the line is stored in the app's own settings, not the repo; nothing is rewritten without asking.
- Stale catalog entries are the catalog side of upkeep (Catalog panel).

### Rollout and measures

Seven PRs, each test-first with its fixture. PRs 1 and 2 alone fix the worst dead end and ship before the rest start.

1. Core: unknown outside calls with candidate keys and match counts, `flowmap unknown`, and reloading `.flowmap/*.toml` on change ([#22](https://github.com/stevethedev/flowmap/pull/22)).
2. App: the teaching dialog (effects in words, clickable arguments, TOML view), preview, append-only save ([#23](https://github.com/stevethedev/flowmap/pull/23)).
3. Catalog panel: grouped entries, stale and dismissed filters, provenance in the Inspector ([#25](https://github.com/stevethedev/flowmap/pull/25)).
4. Find use cases: try before Add, then grouping, added marks and bulk add, then streamed reach ranking ([#26](https://github.com/stevethedev/flowmap/pull/26)).
5. `[[entry_point]]` (`call`, `file` and `jsx`) with built-in node-cron, node-schedule, tRPC, Next.js route and `on*` prop entries ([#27](https://github.com/stevethedev/flowmap/pull/27)).
6. Start a use case here from a function box or an unknown call; rename and remove beside the picker ([#28](https://github.com/stevethedev/flowmap/pull/28)).
7. Upkeep: background check, repair with preview, the one-time key-site offer ([#29](https://github.com/stevethedev/flowmap/pull/29)).

| Measure | Target | Result, 2026-12-14 |
| --- | --- | --- |
| A private monorepo, fresh clone: teach one real unknown call (a CRM client method) without opening a TOML file | under 60 s | Not met at first: no CRM call was listed, because commands call `providers.crm.<method>` through `CrmApi`, an interface in the project. Such calls are now listed (`@acme/crm` `Providers.crm.createDeal`); the timed run in the app is not done yet. |
| Private monorepo queues linked | higher once cron entry points exist | 33 of 53 before PR 5 and after it: the schedules are BullMQ repeatable jobs (`QueueClient.add` with `repeat`), not node-cron. Read as Scheduler use cases (Rule 6.18), with `repeat_arg = 2` on the project's `QueueClient.add` entry: 47 of 50 consumed queues have a producer. |
| Private monorepo schedules (BullMQ repeatable jobs) | each one a Scheduler use case that analyzes | 21 suggested. With repeat\_arg = 2 on the project's QueueClient.add entry, all 21 analyze; without it, none do. Consumed queues with a producer go from 33 to 47 of 50; the 3 left are author lookup, search topic and the Hello Citizen landing page. Suggesting all 311 use cases takes 3.4 s and analyzing them 6.0 s on a Mac. The project's own catalog now has the line, and the measure on it gives the same numbers. |
| Private monorepo suggestions that analyze | all | 310 of 311: 117 Client, 103 Queue, 70 User (DOM events), 21 Scheduler. The one left is a click handler in a render prop handed to react-aria's `Dialog`, which the walk does not run. |
| cal.com `suggest` | proposes `reserveSlot` (hand-written today) | not run |
| Acceptance checks, `gaps-only none` included | unchanged: unknown outside calls are not gaps | not run on the corpora |

The private monorepo was measured on the Dec 9 checkout at Tier 1, with the trial's catalog and the `dispatch` sink. Before is commit `c582815` (PR 4); after is `feat/upkeep`, which includes the fix for DOM events named by a prop (15 suggestions had failed).

Usability: one moderated session with a teammate new to Flowmap, on a repo they know, after PR 2 and again after PR 4. Tasks: "find the flow that sends email" and "make the diagram show where this data goes". Note where they hesitate and the words they use for effects: the teaching dialog's labels are a guess until someone reads them cold.

Review, 2026-12-15: Copilot reviewed all seven PRs twice. In the first round 62 of 65 comments were applied and 3 answered on their threads; in the second, 39 of 51 were applied, 11 were already fixed and 1 was answered. Open follow-ups: the folders are walked twice when a project opens; a tsconfig alias that does not resolve is read as outside; a preview drawn late can still cover a newer redraw (draws are not serialized); a mutator entry is matched for removal only by its place in the file; an entry point's `event` is matched case-sensitively; numeric keys and line sites share one map; a stale repair try is dropped without moving the try generation; an inner const does not shadow an outer queue client of the same name.

## Groups

Folders carry one axis, often the technical layer (`routes/`, `services/`, `db/`). A reader of someone else's repository often wants another, its responsibilities ("these four folders are billing"), and cannot move the code. A group names some of one folder's direct children as one box, in `.flowmap/groups.toml` (spec: Rule 10.6):

```toml
version = 1

[[group]]
members = ["flowmap-lang-*"]
name = "Languages"
note = "One frontend per language"
parent = "crates/"
```

- **A tree stays a tree.** A group sits between its parent (a folder of the project, or `.`) and the children its `members` globs match by name, so new files join on their own. A child is in one group at most, the first that matches; groups do not nest. Closed boxes are still folded from the function-level trace (`Tree::chain` puts the group in each member's chain, and `Tree::fold` does the rest), so balance, closed-box annotations and incremental-equals-rebuild hold unchanged. With no groups the boxes are the folders'.
- **Parents are folders of the project**, and each use case sees them from its own source folder (`Groups::for_source`): a group whose parent is outside the analyzed folder, or above it, is left out of that use case. The CLI's `--groups` takes parents as folders of the analyzed folder, as its box ids are.
- **A claim, shown as one.** A group is a `BoxKind::Group` box, `group:<parent>|<slug>`, labelled by its name and drawn with a dashed border, open or closed, in the app and the SVG export. The Inspector shows its note and says a person named it. Names are escaped wherever they are drawn or exported, as code names are.
- **Flagged, never fixed.** `Groups::check` lists a parent that is not a folder, a member pattern that matches nothing on disk, and a child already in an earlier group, which leaves a group holding nothing; the Diagnostics panel lists them (`group_problems`). A file that does not read keeps the last settings, as a broken catalog does.
- **Groups only redraw.** They never change what the analysis finds, so when `groups.toml` is all that changed (`Project::analyzes_alike`), the app makes the tree of the analysis on screen again (`Analysis::regroup`) and the webview redraws, without running the use case. A diagram kept over a file that does not parse runs instead, so the stale mark stays honest.
- **Made in the app too.** The Inspector offers "Group with siblings…" on a folder or file directly in the system or a folder, and "Edit group…" and "Remove group" on a group. Shift-, Cmd- or Ctrl-clicking sibling boxes on the canvas picks them (a dashed outline), and "Group these…" opens the same panel with them ticked; the panel's checkboxes are the keyboard's way in. The webview sends box ids only: Rust writes each member as its box's own name and the parent from the project's root (`Groups::project_parent`), refuses a box another group holds, and keeps an edited group's patterns as written. `groups.toml` is changed through `toml_edit` (keys sorted, the comment above a group kept on an edit and removed with it), the whole file must still read as groups, and an edit or removal is refused when the group at that place in the file is no longer the one the app read. The diagram is then drawn again without running the use case.
- Not yet: groups in the system view.

## Persistence

Three kinds of data, each with its own owner and location.

| Data | Location | Shared |
| --- | --- | --- |
| Analysis cache (mtime, size, hash, FileFacts, extractor version) | SQLite in the app data directory, one per workspace | No; safe to delete |
| Project config | `.flowmap/` at repo root, TOML | Yes, committed |
| Personal view state (expanded set, camera, selection, filters) | Local SQLite | No |

A bumped extractor version invalidates the cache automatically.

```
.flowmap/
  use-cases.toml  # each use case's folder, entry and actor
  catalog.toml    # the project's boundary entries
  groups.toml     # children of folders named as one box
  names.toml      # names given to data in the app
```

TOML keys are sorted, one entry per line, to minimize merge conflicts.

`.flowmap/` holds four files, each with an optional `version = 1`: `use-cases.toml` (each use case's source folder, tsconfig, entry, actor and, for a handler, its `site`), `catalog.toml` (the project's boundary entries), `groups.toml` (see Groups) and `names.toml` (names given in the app, one table per use case). People write the first three; Flowmap writes `names.toml`, inside the project only, through a temporary file and a rename. A `config.toml` (ignore patterns, test filtering), `notes.toml` (descriptions) and committed `views/` are planned, not built.

### Onboarding features

- **Descriptions** seed from each folder's README.md first paragraph and each package.json description, overridable in notes.toml.
- **Saved views** are committed guided tours (e.g. "How payments work"): a named set of expanded containers, filters and focus.

### Determinism

Nodes and edges are sorted by ID before layout so every teammate sees the same diagram for the same code and config.

## Notation and export

The notation is a data flow diagram in Gane–Sarson style: actors, rounded processes, open-ended stores and labelled exchanges, as defined in the data flow model. UML class notation is dropped from the main view; a class's members appear in the inspector.

### Export

| Format | Use | Version |
| --- | --- | --- |
| Mermaid | Renders in GitHub and GitLab Markdown | First |
| SVG | Exact image of the current view | First |
| JSON | Graph for other tools | First |
| PlantUML | Fuller UML fidelity | Later |
| Structurizr DSL | Teams using C4 tooling | Later |

**First version (2026-12-09):** Mermaid (as Markdown with a Mermaid block), SVG and JSON, from the app's Export menu and from the CLI (`--format mermaid|markdown|json`; SVG needs the app's layout). The SVG is drawn in Rust from the box and label positions the webview laid out, so escaping lives in one tested place.

Exports apply to the current view or a saved view, never the whole graph. In CI this keeps docs current:

```
flowmap export --view "How payments work" --format mermaid > docs/payments.md
```

## Edge cases and safeguards

| Issue | Resolution |
| --- | --- |
| Broken file mid-edit | Keep last good facts, show a stale badge, recover on next valid save. A never-valid new file gets a stale node with no edges. Last good facts persist in the cache. First version (2026-12-09): the whole last good diagram stays on screen, marked Stale with the file and line, until a clean save; the diagnostics panel lists every file that does not parse. |
| Useless folder levels | Chain compression: a folder whose only code-bearing child is one folder merges with it (`apps/web/src`). Users can split chains in config.toml. |
| Aliases in executable config | Never execute repo code. Statically extract `resolve.alias` from vite, webpack and next configs when it is literal strings or `path.resolve(__dirname, '…')`; otherwise unresolved, with a diagnostics hint to add it under `[aliases]` in config.toml. |
| pnpm symlinks | Resolve to real paths; inside the workspace and outside node\_modules means an internal edge to that package. Covered by a pnpm fixture. |
| Cycles | Two-headed edge plus a cycle badge; clicking lists the cycle's members. |
| Trust | Diagnostics panel: resolution rate, unresolved imports, stale files, index timings. First version (2026-12-09), with the use case's gaps. |
| Security | See Security: all reads and writes go through a workspace-scoped filesystem layer. No network, no telemetry by default. |
| Config evolution | `version` key in config.toml from day one, with migrations. First version (2026-12-10): \`.flowmap/use-cases.toml\` and \`.flowmap/catalog.toml\` may start with \`version = 1\`; a newer version is refused with a message to update Flowmap, so a file is never misread. There is nothing to migrate yet. |
| Accessibility | Outline tree view of the same hierarchy for keyboard and screen-reader users. First version (2026-12-09): a Diagram/Outline switch; a WAI-ARIA tree of the open boxes, each with the exchanges it asks, driven by the arrow keys, Enter, Home and End. |

### Entry points

Entry points get a badge. Files with no incoming edges that are not entry points or tests are subtly marked "possibly unused."

| Source | Certainty |
| --- | --- |
| package.json main, module, bin, exports | Certain |
| File paths in package.json scripts | Inferred |
| `<script type="module" src>` in root index.html | Certain |
| Test files by pattern (`*.test.ts`, `__tests__/`) | Certain, marked test |
| Next.js conventions (page, route, layout) | Plugin, milestone two |

## Security

The opened repo is untrusted input, always: the attacker controls every file, file name, symlink, `.git/` and `.flowmap/`. The CLI in CI faces the same attacker through pull requests from forks.

### Standing rules

- No repo content is ever executed: no configs, no plugins, no git hooks or git config.
- Framework support is built in, never loaded from the repo.
- Every read and write goes through the workspace-scoped filesystem layer.

The type checker runs as `tsc --api` without `--runExternalCode`, so tsconfig `plugins` and any other code from the repo never execute; it only reads files. It never installs dependencies or runs package scripts; when a project's dependencies are missing, types from them are unknown and those calls stay gaps.

### Findings and fixes

| Severity | Risk | Fix |
| --- | --- | --- |
| Critical | Symlinks, tsconfig `extends` and aliases read files outside the workspace (e.g. `README.md` → `~/.aws/credentials`); Tauri capabilities do not restrict the Rust core | All reads via `cap-std` rooted at the workspace, also used as `oxc_resolver`'s filesystem; anything outside becomes unresolved or external and is never read |
| Critical | Writes through planted symlinks (`.flowmap/groups.toml` → `~/.zshrc`; CLI output paths) | Temp file plus atomic rename in a verified directory; refuse if target or any parent is a symlink; CLI writes its own output file |
| High | Spawning `git` runs commands from repo `.git/config` (e.g. `core.fsmonitor`) | `gix` read-only; never spawn `git`; ignore config options that execute programs |
| High | Cross-Site Scripting (XSS) from file names, symbols, READMEs, notes reaches Tauri commands | Strict Content Security Policy (CSP): no inline or remote scripts, `img-src 'self' data:`; Markdown with raw HTML disabled; commands take node IDs, never paths; devtools off in release |
| High | Export injection via Mermaid `click`/links or SVG scripts | Per-format escaping; strip Mermaid `click` and links; no `<script>` or `<foreignObject>` in SVG; fuzz exporters with hostile names |
| Medium | Resource exhaustion: huge files, deep nesting, symlink loops, file-count bombs | Skip files over 1 MB (configurable, shown as skipped); parse on large-stack threads and catch panics; cap file count, depth and config size |
| Medium | Opening code or links | Editor launched with an argument array, workspace paths only; README links `http`/`https` only, after confirmation |
| Medium | Cache exposes proprietary code structure | Owner-only file permissions; "clear cache for this workspace"; parameterized queries |
| Medium | README tracking pixels leak IP and usage | Blocked by the CSP |
| Low | Bidi-override characters and homoglyphs mislead readers | Render control characters visibly |
| Low | Supply chain | Lockfiles; `cargo-deny` and `npm audit` in CI; updater signing key offline; crash reports opt-in and scrubbed |

## Test corpus

Five open-source repos, each pinned to a commit.

| Repo | Size | Tests | Human-judged |
| --- | --- | --- | --- |
| express | Small | Plain JavaScript, CommonJS require | No |
| hono | Small–medium | Single TS package, subpath exports | Yes |
| excalidraw | Medium | Workspace monorepo, React, barrels | Yes |
| cal.com | Large | Turborepo, tsconfig path aliases, Next.js | Yes |
| vscode | Very large | Scale toward 20,000 files | No |

### Ground truth

- **Resolution accuracy (automated):** a one-time TypeScript 6 API script resolves every import as the reference. Measure resolution rate and agreement, and list every disagreement.
- **Architecture quality (human):** hand-draw the expected top two levels before running the tool. Check that the top level has 3–12 boxes, groupings match, and an unfamiliar reader can explain the repo after five minutes.

* **Data-flow accuracy (reference trace):** the prototype's hand-built Export as PNG trace, every exchange citing its source lines, is what the analyzer must reproduce. Add one hand-traced use case per corpus repo before analyzing it.

### Core invariant: incremental equals full rebuild

- **Property tests** on small fixture repos: random sequences of create, edit, delete, rename and tsconfig changes; the incremental graph and a cold rebuild must serialize identically (sorted JSON).
- **Git history replay** on corpus repos: index commit N, apply 50 commits incrementally, compare with a cold index of commit N+50.
- Asserted only when no files have parse errors, since a cold rebuild has no last good version to fall back on.
- Both run in CI on every change.

### Benchmarks, tracked on every change

| Metric | Target |
| --- | --- |
| Cold index, 2,000 files | Under 10 seconds |
| Single-file update, save to redraw | Under 500 ms |
| Memory on vscode | Baseline 2026-12-09: 2.0 GB peak and 4.2 s for a cold Tier 1 run on vscode at 2f1e4418 (16,572 files, 2-core Linux); tests/scale.rs fails above 3.5 GB or 10 s. Every parsed file is kept for the walk, which is most of the memory |
| Layout determinism | Identical output across two runs |

Measured 2026-12-09 on the corpus, Tier 1, release build, 2-core Linux: express 6 files in 1 ms; hono 268 files in about 0.5 s (Tier 2); excalidraw 536 files in about 1 s (Tier 2, mostly tsc starting); cal.com 5,026 files in about 0.7 s; vscode 16,572 files in about 4.2 s. A save redraws in about 200 ms with the kept compiler.

## Deferred and open items

| Item | Revisit when |
| --- | --- |
| React state hops (setState → re-render → effect) | Direct-call traces match the reference |
| Event buses, stores and dynamic dispatch as async boundaries | Direct-call traces match the reference |
| Multi-service detection (HTTP, queues, OpenAPI, .proto) | Monorepo traces are solid |
| Fetch calls to unresolved hosts as actors | Boundary rules ship |
| Merging single-child boxes into one header | After user testing |
| Graph clustering for oversized folders | Wide levels slow tracing in tests |
| Canvas or WebGL renderer | Visible exchanges outgrow SVG |
| PlantUML and Structurizr export | After first-version exports |
| Additional languages via tree-sitter | TypeScript is solid |

Product name: **Flowmap** (decided 2026-12-05). The command is `flowmap`, config lives in `.flowmap/`, and the crates are flowmap-model, flowmap-lang-ts, `flowmap-core`, `flowmap-cli` and `flowmap-app` (plus the test-only flowmap-lang-toy; see Languages).
