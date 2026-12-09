// Generated from the Rust types by `FLOWMAP_BLESS=1 cargo test -p flowmap-app bindings`.
// Do not edit by hand.

export type BoxKind = "actor" | "system" | "folder" | "file" | "function" | "store";

export type Verb = "reads" | "creates" | "updates" | "delivers";

export type VisibleBox = { id: string, kind: BoxKind, label: string, 
/**
 * The open box this one is drawn inside; `None` at the top.
 */
parent: string | null, open: boolean, 
/**
 * Boxes inside, for a closed box's Open button.
 */
children: number, functions: number, };

export type Exchange = { id: number, asker: string, answerer: string, given: Array<string>, got: Array<string>, 
/**
 * The asker's undecided condition around this exchange (Rule 8.6).
 */
when: string | null, };

export type Note = { box: string, verb: Verb, data: Array<string>, from: Array<string>, };

export type Gap = { box: string, text: string, };

export type Name = { datum: string, 
/**
 * Where it was made, `file:line`, for data numbered apart from a namesake (Rule 2.7).
 */
at: string | null, 
/**
 * Local name in each open box that calls it something else.
 */
locals: Array<[string, string]>, };

export type View = { actors: Array<string>, boxes: Array<VisibleBox>, exchanges: Array<Exchange>, notes: Array<Note>, gaps: Array<Gap>, parts: Array<[string, string]>, names: Array<Name>, };

export type Path = { upstream: Array<string>, downstream: Array<string>, };

export type UseCaseSummary = { id: string, title: string, entry: string, actor: string, };

export type Opened = { name: string, cases: Array<UseCaseSummary>, 
/**
 * Why there are no use cases, when there are none.
 */
problem: string | null, 
/**
 * The use case shown last time this project was open.
 */
last_case: string | null, };

export type Analyzed = { tier: number, millis: number, open: Array<string>, view: View, 
/**
 * Camera and selection from last time, for the webview to restore.
 */
saved: SavedView | null, };

export type Shown = { open: Array<string>, view: View, };

export type Updated = { tier: number, millis: number, 
/**
 * Why the re-analysis failed; the previous analysis stays on screen.
 */
problem: string | null, };

export type SavedView = { open: Array<string>, 
/**
 * `{ x, y, zoom }` as JSON, if a camera was saved.
 */
camera: string | null, 
/**
 * The selection as JSON, if anything was selected.
 */
selection: string | null, };

export type Placed = { id: string, x: number, y: number, w: number, h: number, };

export type LabelAt = { id: number, x: number, y: number, };
