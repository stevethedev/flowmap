# Flowmap

Data flow maps from your code. Flowmap reads a TypeScript codebase without running it and draws what each part
exchanges with the others: `Exchange {Click} For {blob}`, down to the function that makes the blob.

Status: the analyzer passes its first acceptance run (excalidraw's Export as PNG), and a first desktop app shows it.
See `CLAUDE.md` for the plan and `docs/` for the design and analyzer spec.

```sh
cargo test                                   # core and CLI
(cd sidecar && npm ci --ignore-scripts)      # the pinned TypeScript compiler, for Tier 2
```

## The app

```sh
cd crates/flowmap-app/ui && npm ci --ignore-scripts && npm run tauri dev
```

Open a folder that has `.flowmap/use-cases.toml`, one table per use case. Paths are relative to that folder:

```toml
[export-png]
title = "Export as PNG"
source = "packages/excalidraw"      # the folder to analyze
tsconfig = "tsconfig.json"          # for Tier 2; without it, Tier 1
entry = "components/ImageExportDialog.tsx#ImageExportModal"
actor = "User"
event = "Click"
site = "components/ImageExportDialog.tsx:438"
```

Calls into packages mean nothing to Flowmap unless its catalog says so. To teach it a project's own helpers, add
`.flowmap/catalog.toml` (data only; unknown keys are refused):

```toml
[[sink]]                 # hands its payload argument to the user
module = "./download"    # as imported: a package, a workspace path, or "globalThis"
function = "saveFile"
payload = 1

[[exchange]]             # a call another actor answers: arguments go out, the result comes back
module = "@tauri-apps/api/core"
function = "invoke"
actor = "Backend"

[[mutator]]              # methods that change what they are called on
methods = ["draw"]
```

You can also pass the folder on the command line: `npm run tauri -- dev -- -- /path/to/repo`.
To keep a diagram in your docs current, export the view from CI:

```sh
flowmap analyze packages/excalidraw --entry export-png.json --tsconfig tsconfig.json \
  --open . --open data/ --format markdown > docs/export-png.md
```

In the app, Export saves the view on screen as Markdown with Mermaid, an SVG image or JSON.

To build an installable app with the compiler packed in, so Tier 2 works outside this repo:

```sh
(cd sidecar && npm ci --ignore-scripts)
cd crates/flowmap-app/ui && npm run bundle
```

The top level shows the actors and the system as one box. Open a box with its Open button, by double-clicking it,
or with Enter. Click a datum to trace what it is made from and what it becomes.
