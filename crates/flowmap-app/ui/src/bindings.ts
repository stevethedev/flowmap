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

export type Exchange = { id: number, asker: string, answerer: string, given: Array<string>, got: Array<string>, };

export type Note = { box: string, verb: Verb, data: Array<string>, from: Array<string>, };

export type Gap = { box: string, text: string, };

export type Name = { datum: string, 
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
problem: string | null, };

export type Analyzed = { tier: number, millis: number, open: Array<string>, view: View, };

export type Shown = { open: Array<string>, view: View, };
