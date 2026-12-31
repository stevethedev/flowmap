// Generated from the Rust types by `FLOWMAP_BLESS=1 cargo test -p flowmap-app bindings`.
// Do not edit by hand.

export type BoxKind = "actor" | "system" | "usecase" | "group" | "folder" | "file" | "function" | "store";

export type Verb = "reads" | "creates" | "updates" | "delivers";

export type VisibleBox = { id: string, kind: BoxKind, label: string, 
/**
 * The open box this one is drawn inside; `None` at the top.
 */
parent: string | null, open: boolean, 
/**
 * Boxes inside, for a closed box's Open button.
 */
children: number, functions: number, 
/**
 * A group's note (Rule 10.6).
 */
note: string | null, };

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

export type View = { actors: Array<string>, boxes: Array<VisibleBox>, exchanges: Array<Exchange>, notes: Array<Note>, gaps: Array<Gap>, parts: Array<[string, string]>, names: Array<Name>, 
/**
 * Each group on screen and the folders and files it holds (Rule 10.6): what an id alone does not say.
 */
members: Array<[string, Array<string>]>, };

export type Path = { upstream: Array<string>, downstream: Array<string>, };

export type HitKind = "box" | "datum";

export type Change = "added" | "changed" | "removed";

export type BoxChange = { id: string, label: string, kind: BoxKind, change: Change, 
/**
 * For a removed box: the open box it was drawn in.
 */
parent: string | null, };

export type ExchangeChange = { change: Change, 
/**
 * The exchange in the view now, for one added or changed.
 */
id: number | null, asker: string, answerer: string, given: Array<string>, got: Array<string>, 
/**
 * What a changed exchange gave and got then.
 */
was_given: Array<string>, was_got: Array<string>, };

export type Comparison = { boxes: Array<BoxChange>, exchanges: Array<ExchangeChange>, 
/**
 * Boxes shown in both whose annotations or gaps differ.
 */
changed: Array<string>, 
/**
 * Closed boxes with something changed inside them.
 */
inside: Array<string>, };

export type Key = { module: string, function: string, };

export type Start = { 
/**
 * Which argument, by index into the call's `args`.
 */
arg: number, 
/**
 * `file#function`: the function itself, or for one made in the call, the box making it.
 */
entry: string, 
/**
 * `file:KEY` or `file:line`; none for a function of its own.
 */
site: string | null, };

export type UnknownCall = { 
/**
 * `rel:line` of the call.
 */
site: string, 
/**
 * The box that makes the call.
 */
box_id: string, 
/**
 * The keys an entry could take, narrowest first; the first is the call's exact name.
 */
keys: Array<Key>, 
/**
 * What is called, as written: `this.#client.responses.create`.
 */
callee: string, 
/**
 * Each argument as written, in order; an entry's `payload` is an index into these.
 */
args: Array<string>, 
/**
 * The functions it is handed, each as a use case could start from it.
 */
starts: Array<Start>, };

export type Teach = { "kind": "sink", module: string, function: string, payload: number, actor: string | null, target_arg: number | null, 
/**
 * Kept when an entry is edited; the app does not offer it (Rule 6.18).
 */
repeat_arg?: number, } | { "kind": "exchange", module: string, function: string, actor: string, } | { "kind": "callback", module: string, function: string, } | { "kind": "fluent", module: string, function: string, } | { "kind": "ignore", module: string, function: string, } | { "kind": "entry_point", module: string, function: string, handler: number, title: number | null, actor: string, };

export type Preview = { 
/**
 * The view with the entry, for the boxes asked for.
 */
view: View, 
/**
 * What the entry changes in it.
 */
comparison: Comparison, 
/**
 * Whether the call the person started from is no longer unknown.
 */
covers_origin: boolean, 
/**
 * Unknown calls in this use case the entry covers.
 */
matched_here: number, gaps_before: number, gaps_after: number, };

export type Reach = { calls: number, files: number, use_cases: number, };

export type CatalogHit = { 
/**
 * `rel:line` of the call.
 */
site: string, 
/**
 * The entry's table: `sink`, `exchange`, `callback`, `fluent`, `handler` or `ignore`.
 */
kind: string, module: string, 
/**
 * The entry's function as written, `*` and all.
 */
function: string, 
/**
 * The box that makes the call.
 */
box_id: string, };

export type CatalogRow = { kind: string, index: number, module: string, function: string, teach: Teach | null, text: string, 
/**
 * Flowmap's own entry: shown, never edited.
 */
builtin: boolean, };

export type CatalogUse = { row: CatalogRow, calls: number | null, use_cases: number | null, };

export type CatalogList = { entries: Array<CatalogUse>, complete: boolean, };

export type Provenance = { hit: CatalogHit, builtin: boolean, };

export type Commit = { 
/**
 * The full id, to ask for its files by.
 */
id: string, short: string, 
/**
 * The first line of its message.
 */
title: string, author: string, 
/**
 * Seconds since 1970, UTC.
 */
time: bigint, };

export type CodeTarget = { "kind": "box", id: string, } | { "kind": "line", asker: string, answerer: string, };

export type EditorChoice = { chosen: string, 
/**
 * Id and name of each.
 */
known: Array<[string, string]>, };

export type Hit = { kind: HitKind, 
/**
 * The box to show: the box itself, or where the datum is made or first passed.
 */
box: string, 
/**
 * What matched: the box's label, or the datum's.
 */
label: string, 
/**
 * Where it is: the box's container, or for a datum the box it is shown in and, when
 * that is what matched, the name the code calls it there.
 */
detail: string, datum: string | null, };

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
saved: SavedView | null, 
/**
 * Files, syntax errors, imports and stage times, for the diagnostics panel.
 */
diagnostics: Diagnostics, };

export type Shown = { open: Array<string>, view: View, };

export type Renamed = { shown: Shown, label: string | null, };

export type StartFrom = { "kind": "box", id: string, } | { "kind": "call", site: string, key: Key, arg: number, };

export type Health = { id: string, 
/**
 * What the use case says now.
 */
entry: string, site: string | null, 
/**
 * Why its entry or site finds nothing; none when it is fine.
 */
problem: string | null, 
/**
 * Where a broken one may have gone, each from a name in the code.
 */
candidates: Array<Candidate>, 
/**
 * For a line site whose function a keyed call is handed: the key site, which survives
 * edits above it.
 */
key_site: string | null, };

export type Candidate = { entry: string, site: string | null, why: string, };

export type Repoint = { "kind": "candidate", id: string, } | { "kind": "box", id: string, } | { "kind": "key" };

export type Draft = { entry: string, site: string | null, 
/**
 * The function's name, or the call's and its key: what the person sees first.
 */
title: string, 
/**
 * The analysis it was drawn from (`App::shown`): a line site names whatever is on that line, so a draft from
 * an analysis since replaced may name another function there, and is refused.
 */
shown: number, };

export type Started = { id: string, opened: Opened, };

export type SuggestedUseCase = { id: string, title: string, entry: string, actor: string, site: string | null, 
/**
 * `file:line` of what was found.
 */
at: string, 
/**
 * The workspace package it is in, for grouping.
 */
package: string | null, 
/**
 * The use case already added for it, by id: the row opens it rather than adding it.
 */
added: string | null, };

export type Rank = { actors: Array<string>, queues: number, lines: number, };

export type Toggle = { id: string, opening: boolean, };

export type Ranked = { id: string, rank: Rank | null, error: string | null, done: number, total: number, };

export type Updated = { tier: number, millis: number, 
/**
 * Why the re-analysis failed; the previous analysis stays on screen.
 */
problem: string | null, 
/**
 * The new run's diagnostics, when it ran. With a broken file in them, the diagram on
 * screen is the last good one (design: Edge cases).
 */
diagnostics: Diagnostics | null, 
/**
 * The diagram on screen is older than the code: a file does not parse.
 */
stale: boolean, };

export type Diagnostics = { 
/**
 * Source files read.
 */
files: number, 
/**
 * Files with a syntax error: the diagram is not trusted while any is listed.
 */
broken: Array<Broken>, 
/**
 * Imports of workspace files (relative, or a workspace package by name).
 */
imports: number, 
/**
 * Of those, the ones that name a file the workspace has.
 */
resolved: number, 
/**
 * The ones that do not, at most 50.
 */
unresolved: Array<Unresolved>, 
/**
 * Distinct packages imported from outside the workspace.
 */
packages: number, 
/**
 * Milliseconds per stage, in order.
 */
stages: Array<Stage>, };

export type GroupProblem = { 
/**
 * The group's name, as written.
 */
group: string, problem: string, };

export type GroupDraft = { parent: string, label: string, children: Array<DraftChild>, 
/**
 * The ids of the children the edited group holds by their own name.
 */
ticked: Array<string>, group: DraftGroup | null, };

export type DraftChild = { id: string, label: string, kind: BoxKind, 
/**
 * The name of another group that holds it: it cannot be ticked.
 */
held_by: string | null, 
/**
 * The member pattern of the group being edited that holds it, when that is not its own name.
 */
by_pattern: string | null, };

export type DraftGroup = { id: string, name: string, note: string | null, 
/**
 * Members that are not the own name of a box listed: patterns, and names this use case does not reach.
 */
kept: Array<string>, };

export type GroupEdit = { parent: string, 
/**
 * The group edited; none for a new one.
 */
group: string | null, name: string, note: string | null, 
/**
 * Child box ids.
 */
members: Array<string>, 
/**
 * Members of the edited group kept as written.
 */
kept: Array<string>, };

export type Broken = { file: string, line: number, message: string, };

export type Unresolved = { file: string, specifier: string, };

export type Stage = { name: string, millis: number, };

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

export type Point = { x: number, y: number, };

export type Rect = { x: number, y: number, w: number, h: number, };

export type Line = { exchanges: Array<number>, points: Array<Point>, card: Rect | null, };

export type UpdateSettings = { 
/**
 * The running version, from the bundle.
 */
version: string, 
/**
 * Look for a newer release shortly after launch and every few hours.
 */
auto_check: boolean, };

export type UpdateOffer = { version: string, 
/**
 * The running version.
 */
current: string, 
/**
 * What's new: the release's section of CHANGELOG.md.
 */
notes: string | null, };

export type UpdateProgress = { 
/**
 * 0 to 100, or nothing while the server has not said how big the download is.
 */
percent: number | null, };
