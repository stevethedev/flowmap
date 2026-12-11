# Flowmap

Data flow maps from your code. Flowmap reads a TypeScript or JavaScript codebase **without running it** and draws
what each part exchanges with the others, one line at a time: `Exchange {request} For {result}`, from the actor
who starts a use case down to the function that makes each value. Every box opens to show what is inside it.

It is deterministic: the same code gives the same diagram. It never executes your code, its configs, its package
scripts or its git hooks.

See `docs/` for the design and the analyzer spec, and `CLAUDE.md` for how the code is laid out.

## Running it

You need Rust (the version in `rust-toolchain.toml`), Node.js with npm, and on Linux the system libraries Tauri
lists for WebKitGTK.

```sh
cd crates/flowmap-app/ui && npm ci --ignore-scripts && npm run tauri dev
```

To pass a folder on the command line: `npm run tauri -- dev -- -- /path/to/repo`.

For Tier 2 (types from the TypeScript compiler, below), install the pinned compiler once:

```sh
(cd sidecar && npm ci --ignore-scripts)
```

### Building the app

```sh
(cd sidecar && npm ci --ignore-scripts)
cd crates/flowmap-app/ui && npm run bundle
```

This builds an installable app with the compiler packed in, so Tier 2 works outside this repository. The result
is under `target/release/bundle/` (`.app` and `.dmg` on macOS). It is not signed: on macOS, open it the first time
with right-click → Open. Signing and notarizing need an Apple Developer ID; set `APPLE_SIGNING_IDENTITY` and the
notarization variables Tauri documents before `npm run bundle` to sign it.

## A project's `.flowmap` folder

Flowmap reads three files from `.flowmap/` at the top of the folder you open. All of them are data, read as TOML;
unknown keys are refused.

### `use-cases.toml`: what to draw

One table per use case. Paths are relative to the folder you opened.

```toml
[submit-decision]
title = "Submit an enrichment decision"
source = "."                                   # the folder to analyze
tsconfig = "tsconfig.json"                      # for Tier 2; leave it out for Tier 1
entry = "apps/api/src/routes/enrichment-queue.ts#enrichmentQueueRoutes"
actor = "Client"                                # who starts it: Client, User, Queue, Host…
site = "apps/api/src/routes/enrichment-queue.ts:SUBMIT_ENRICHMENT_DECISION_ROUTE"
```

- `entry` is `file#function`, or `file#Class.method`.
- `site`, for an entry that registers handlers (routes, event listeners), names the one handler to draw: by line,
  `file:42`, or by the key of the call it is handed to, `file:SUBMIT_ROUTE` or `file:petition-enrichment:completed`.
  A key keeps working when lines above it change.
- `event`, for a UI handler, names the datum the actor hands it, such as `Click`.

You rarely write these by hand: **Find use cases** in the app reads the code and suggests them. It finds route
registrations (`app.route({ url, handler })`, `app.get("/path", handler)`), queue stages (a `handle` or `process`
method taking a job) and a worker's stage events (`worker.on("<stage>:completed", handler)`). Add the ones you want
with one click.

### `catalog.toml`: what package calls mean

A call into a package means nothing to Flowmap unless its catalog says so. A built-in catalog covers Prisma
(every model's queries, raw queries and `$transaction`), Fastify (routes, `reply`), `fetch`, Node's
`ServerResponse`, Next.js API responses, the clipboard and `browser-fs-access`; add a project's own helpers here.
In `function`, `*` stands for any one name: `PrismaClient.*.*` is every model's every query.

```toml
[[exchange]]             # a call another actor answers: arguments go out, the result comes back
module = "@tauri-apps/api/core"
function = "invoke"
actor = "Backend"

[[sink]]                 # hands one argument to an actor and gets nothing back
module = "./download"    # as imported: a package, a workspace path, or "globalThis"
function = "saveFile"
payload = 1              # which argument is handed over
actor = "User"           # leave it out to hand it to the use case's own actor

[[sink]]                 # a method on any value the code was handed, by name alone
module = "*"
function = "dispatch"    # context.dispatch(QueueName.SocialIngestionFilter, job)
payload = 1
target_arg = 0           # the argument that names where it goes: here, the queue
actor = "Queue"

[[callback]]             # runs the function it is given with a value like its receiver
module = "@prisma/client"
function = "PrismaClient.$transaction"

[[fluent]]               # returns its receiver: reply.code(201) is reply
module = "fastify"
function = "FastifyReply.code"

[[handler]]              # is handed a function it will call with parameters of these types
module = "fastify"
function = "FastifyInstance.route"
option = "handler"       # the function is this key of an object argument
params = ["FastifyRequest", "FastifyReply"]

[[mutator]]              # methods that change what they are called on
methods = ["draw"]
```

### `names.toml`: names you gave data

Each piece of data keeps one name as it moves through the system. Where the code calls it different things, or
something unhelpful, rename it in the app (trace a datum, then **Rename**); the app writes the name here, per use
case:

```toml
[submit-decision]
"apps/api/src/controller/enrichment-queue.ts#SubmitEnrichmentDecisionController.control=result" = "decision"
```

## Using the app

- **The diagram.** The top level shows the actors and the code as one box. Open a box with its Open button, by
  double-clicking it, or with the Right arrow in the **Outline**, the same diagram as a tree for the keyboard and
  screen readers.
- **Trace a datum.** Click a datum on any line to see what it is made from and what it becomes; everything else
  fades.
- **Search.** Press `/` or Ctrl/Cmd+F to find a function, file or datum by name, even inside closed boxes. Enter
  opens the boxes it is in and takes you there.
- **Jump to the code.** Select a box or a line; **In the code** lists where it is, each place opening in your
  editor at that line. Choose VS Code, Cursor, IntelliJ IDEA, WebStorm, Zed or the file's default app beside it.
- **Compare with an earlier commit.** Pick a commit under **Compare with**: new boxes and lines are outlined green,
  changed ones amber (a changed line also says what it was), closed boxes with changes inside are marked, and the
  side panel lists what is gone. Both sides are read at Tier 1; the earlier commit is read from git's objects, and
  nothing in the repository runs.
- **System view.** "System: all use cases", first in the use-case picker, draws every use case as one box with the
  actors, tables and queues they share. A queue joins the use case that adds a job to the one that runs it, so
  pipelines read as chains. Open a use case's box to see its own diagram.
- **Live.** Save a file and the diagram updates; what changed is highlighted.
- **Export.** Markdown with Mermaid, an SVG image, or JSON of the view on screen.
- **Diagnostics.** Files read, syntax errors, imports that did not resolve and how long each stage took.

### Tier 1 and Tier 2

Tier 1 reads the code alone. Tier 2 also asks the pinned TypeScript compiler for types, which resolves more calls
(through interfaces, generics and declaration files). A use case with a `tsconfig` runs at Tier 2 when the compiler
is installed. Neither runs your code; Tier 2 runs only the compiler shipped with Flowmap.

#### Setting up Tier 2 for a project

The compiler needs what your editor needs to type-check the project. Flowmap never does any of this itself,
because each step runs the project's own tooling: you run it, in the project's folder.

1. **Install the compiler Flowmap uses**, once: `(cd sidecar && npm ci --ignore-scripts)` in this repository.
   (A bundled app already has it.)
2. **Install the project's packages**, with your package manager: `pnpm install --ignore-scripts`,
   `npm ci --ignore-scripts` or `yarn install --ignore-scripts`. Types are all Flowmap needs, so the packages' own
   install scripts can be skipped; if a later step fails without them, install again without the flag. Close
   Flowmap while it runs, or it will redraw for every file that arrives.
3. **Generate the code the repository does not commit**: a Prisma client (`prisma generate`, often a `db:generate`
   script), GraphQL or OpenAPI types, and the like. Until it exists, calls into it read as unresolved.
4. **Give each use case a `tsconfig`** in `.flowmap/use-cases.toml`, the one for the package its entry is in:
   `tsconfig = "apps/api/tsconfig.json"`. Not a root config that only lists project references
   (`"files": []`): the compiler would see no files.
5. **Check it.** Reopen the folder: the status bar says **Tier 2**, and **Diagnostics** lists the imports that
   still did not resolve. If those are mostly your own workspace packages and their `package.json` points at a
   build folder (`dist/`), build them (`pnpm build`) and reopen.

Repeat step 3 when its source changes, such as a new Prisma model.

## Command line

```sh
cargo run -p flowmap-cli -- <command>
```

| Command | What it does |
|---|---|
| `analyze <src> --entry <entry.json>` | Print the use case's trace. `--tier 1\|2`, `--tsconfig`, `--catalog`, `--names`, `--level fn\|file\|folder` |
| `analyze … --open <box>… --format mermaid\|markdown\|json` | Print the view with those boxes open; `--reveal <box>` also opens the boxes it is in |
| `analyze … --search <query>` | Print the boxes and data whose names hold it |
| `suggest <src>` | Print the use cases found in the code, as `use-cases.toml` tables |
| `system <src> --entry <entry.json>…` | Print the system view: each use case's exchanges with actors |
| `commits <src>` | List the commits from the one checked out |
| `compare <src> --entry <entry.json> --rev <commit>` | Print what differs since that commit: `+` new, `-` gone, `~` changed, `*` changed inside. `--open`, `--reveal`, `--json` |
| `check-trace <file>`, `fmt-trace <file>` | Validate a trace, or print it in canonical form |

`entry.json` holds one use case: `{ "entry": "src/app.ts#save", "actor": "User", "event": "Click" }`, with `site`
when it needs one.

To keep a diagram in your docs current, export it from CI:

```sh
flowmap analyze packages/excalidraw --entry export-png.json --tsconfig tsconfig.json \
  --open . --open data/ --format markdown > docs/export-png.md
```

## What Flowmap will not do

- Run any of the code it reads, its configs, package scripts, plugins or git hooks.
- Follow a symbolic link, or read a file over 1 MB.
- Let the window name a file: it names boxes, and the app finds and checks every path itself.
- Write in the folder you opened, except `.flowmap/use-cases.toml` and `.flowmap/names.toml` when you add a use
  case or rename data. It keeps where you were (open boxes, camera, editor) in its own data folder, and an export
  goes where you save it.

## Developing

```sh
cargo test                                        # core and CLI
cargo test -p flowmap-app                         # the app's Rust side
(cd crates/flowmap-app/ui && npm run check)       # the webview: types, lint, format, unused code
(cd crates/flowmap-app/ui && npm test)            # the webview's unit tests
```

Each analyzer rule has fixtures under `fixtures/<rule>/<name>/`: `src/`, `entry.json` and the `expected.trace` it
must give. To write a fixture's expected trace from what the analyzer gives now, create an empty
`expected.trace` and run:

```sh
FLOWMAP_BLESS=1 FLOWMAP_FIXTURE=actors/stage-events cargo test -p flowmap-core --test fixtures
```

The acceptance runs on real projects (excalidraw, hono, express, cal.com) run when their checkouts are named:
`FLOWMAP_EXCALIDRAW=… FLOWMAP_HONO=… FLOWMAP_EXPRESS=… FLOWMAP_CALCOM=… cargo test -p flowmap-core`.

The webview's TypeScript types are generated from Rust: `FLOWMAP_BLESS=1 cargo test -p flowmap-app bindings`.
