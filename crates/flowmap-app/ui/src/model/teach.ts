// Teaching Flowmap a call it could not follow (design: Teaching Flowmap): the effects a
// person picks from in plain words, and the catalog entry each one stands for.
import type { Key, Preview, Reach, Teach, UnknownCall, View } from "../types";
import { plural } from "./since";

export type Effect = "sends" | "asks" | "store" | "runs" | "registers" | "chains" | "nothing";

export interface EffectChoice {
  readonly id: Effect;
  readonly label: string;
  /** Whether it reaches an actor, whom the person names. */
  readonly actor: boolean;
  /** Whether the person clicks an argument: the one it sends, or the function it registers. */
  readonly arg: boolean;
}

/** In the order a person reads them; none is chosen until they choose (no guessing an actor). */
export const EFFECTS: readonly EffectChoice[] = [
  { id: "sends", label: "Sends data out to someone", actor: true, arg: true },
  { id: "asks", label: "Asks someone and gets an answer", actor: true, arg: false },
  { id: "store", label: "Reads or writes a store or database", actor: true, arg: false },
  { id: "runs", label: "Runs a function I give it", actor: false, arg: false },
  { id: "registers", label: "Registers a function that runs later: a job, a route, a schedule", actor: true, arg: true },
  { id: "chains", label: "Returns the same object, for chaining", actor: false, arg: false },
  { id: "nothing", label: "Nothing that matters", actor: false, arg: false },
];

export interface TeachForm {
  readonly effect: Effect | null;
  readonly actor: string;
  /** A sink that sends back to the use case's own actor (the one that started it), so it names none. */
  readonly ownActor?: boolean;
  /** The argument it sends, or the function it registers, by index into the call's arguments. */
  readonly arg: number | null;
  /** The argument an entry point is titled from, when an entry written by hand names one; else the first before the function. */
  readonly title?: number | null;
  /** Where the entry applies: one of the call's keys. */
  readonly key: Key;
  /** A sink's fields the form does not ask for, kept as the entry had them when it is edited. */
  readonly targetArg?: number | null;
  /** A schedule sink's options argument (Rule 6.18), kept the same way. */
  readonly repeatArg?: number;
}

export function emptyForm(call: UnknownCall): TeachForm {
  return { effect: null, actor: "", arg: null, key: call.keys[0] ?? { module: "", function: "" } };
}

/** What the actor field asks: whom a call reaches, or for an entry point, who starts what it registers. */
export function whoLabel(effect: Effect | null): string {
  return effect === "registers" ? "Who starts it" : "Who it reaches";
}

/** Whether the form is a sink sending back to the use case's own actor, so it names none. */
export function sendsBack(form: TeachForm): boolean {
  return form.effect === "sends" && form.ownActor === true;
}

/** One word, as the trace holds actors: letters, digits and `_`. */
export const ONE_WORD = /^[\p{L}\p{N}_]+$/u;

/** The entry the form describes, or what is still missing. */
export function entryOf(form: TeachForm, call: UnknownCall): { entry: Teach } | { problem: string } {
  const choice = EFFECTS.find((e) => e.id === form.effect);
  if (!choice) return { problem: "Pick what the call does." };
  const actor = form.actor.trim();
  const ownActor = sendsBack(form);
  if (choice.actor && !ownActor && !ONE_WORD.test(actor)) {
    if (choice.id === "registers") return { problem: "Name who starts it, in one word: Queue, Scheduler." };
    return { problem: "Name who it reaches, in one word: OpenAI, Database." };
  }
  const { module, function: fn } = form.key;
  const argMissing = form.arg === null || form.arg < 0 || form.arg >= call.args.length;
  switch (choice.id) {
    case "sends":
      if (argMissing) return { problem: "Click the argument it sends." };
      return {
        entry: {
          kind: "sink",
          module,
          function: fn,
          payload: form.arg,
          actor: ownActor ? null : actor,
          target_arg: form.targetArg ?? null,
          ...(form.repeatArg === undefined ? {} : { repeat_arg: form.repeatArg }),
        },
      };
    case "registers": {
      if (argMissing) return { problem: "Click the function it registers." };
      const title = form.title === undefined ? (form.arg === 0 ? null : 0) : form.title;
      return { entry: { kind: "entry_point", module, function: fn, handler: form.arg, title, actor } };
    }
    case "asks":
    case "store":
      return { entry: { kind: "exchange", module, function: fn, actor } };
    case "runs":
      return { entry: { kind: "callback", module, function: fn } };
    case "chains":
      return { entry: { kind: "fluent", module, function: fn } };
    case "nothing":
      return { entry: { kind: "ignore", module, function: fn } };
  }
}

/** A key as a scope: "Only" the exact call, "Every" call a wider one matches, with its reach once counted. */
export function scopeLabel(key: Key, reach: Reach | null): string {
  const what = `${key.function.includes("*") ? "Every" : "Only"} ${key.function}`;
  if (!reach) return what;
  const calls = plural(reach.calls, "call", "calls");
  const files = plural(reach.files, "file", "files");
  return `${what} · ${calls} in ${files} · ${plural(reach.use_cases, "use case", "use cases")}`;
}

/** What the preview shows, a short line each. */
export function previewLines(p: Preview): string[] {
  const out: string[] = [];
  const actors = p.comparison.boxes.filter((b) => b.change === "added" && b.kind === "actor").map((b) => b.label);
  if (actors.length > 0) out.push(`+${plural(actors.length, "actor", "actors")} (${actors.join(", ")})`);
  const boxes = p.comparison.boxes.filter((b) => b.change === "added" && b.kind !== "actor").length;
  if (boxes > 0) out.push(`+${plural(boxes, "box", "boxes")}`);
  // The boxes the canvas marks changed or changed inside, as `sinceOf` marks them, and the boxes gone.
  const changedBoxes = p.comparison.changed.length;
  if (changedBoxes > 0) out.push(`${plural(changedBoxes, "box", "boxes")} changed`);
  const inside = p.comparison.inside.filter((id) => !p.comparison.changed.includes(id)).length;
  if (inside > 0) out.push(`${plural(inside, "closed box", "closed boxes")} changed inside`);
  const removed = p.comparison.boxes.filter((b) => b.change === "removed").length;
  if (removed > 0) out.push(`${plural(removed, "box", "boxes")} gone`);
  const lines = (c: string): number => p.comparison.exchanges.filter((x) => x.change === c).length;
  const [added, changed, gone] = [lines("added"), lines("changed"), lines("removed")];
  if (added + changed + gone > 0) {
    const parts = [
      added > 0 ? `+${plural(added, "line", "lines")}` : "",
      changed > 0 ? `${changed} changed` : "",
      gone > 0 ? `${gone} gone` : "",
    ];
    out.push(parts.filter((x) => x !== "").join(", "));
  }
  if (out.length === 0) out.push("No change in this view");
  const delta = p.gaps_after - p.gaps_before;
  if (delta < 0) out.push(`${plural(-delta, "gap", "gaps")} closed`);
  if (delta > 0) out.push(plural(delta, "new gap", "new gaps"));
  return out;
}

/** Why Save is not offered yet, or null when it is. */
export function saveBlock(p: Preview | null): string | null {
  if (!p) return "Preview it first.";
  if (p.matched_here === 0) return "This entry matches no call here: pick a key the call has.";
  if (!p.covers_origin) return "This entry misses the call you started from: pick a key the call has.";
  return null;
}

/** The actors the view names, to offer as the one a call reaches. */
export function actorsOf(v: View | null): string[] {
  return [...new Set((v?.boxes ?? []).filter((b) => b.kind === "actor").map((b) => b.label))].sort();
}

/** The boxes that hold a box of the code, deepest first, as its id names them (the core's `Tree::chain`), with each
 * group on screen put between its parent and the folder or file it holds: an id does not say which group that is. */
function holders(id: string, members: readonly (readonly [string, readonly string[]])[] = []): string[] {
  if (id.startsWith("actor:")) return [id];
  const path = id.startsWith("store:") ? id.slice("store:".length) : id;
  const hash = path.indexOf("#");
  const file = hash < 0 ? path : path.slice(0, hash);
  const folderOnly = file.endsWith("/");
  const dirs = file.replace(/\/+$/, "").split("/");
  const out = ["."];
  const groupOf = (child: string): string | undefined => members.find(([, kids]) => kids.includes(child))?.[0];
  const push = (child: string): void => {
    const g = groupOf(child);
    if (g !== undefined) out.push(g);
    out.push(child);
  };
  let folder = "";
  for (const d of dirs.slice(0, folderOnly ? dirs.length : dirs.length - 1)) {
    folder += `${d}/`;
    push(folder);
  }
  if (!folderOnly && file !== "") push(file);
  if (hash >= 0) out.push(id);
  return out.reverse();
}

/** The deepest box on screen that holds `id`, or null when none does. `members` are the view's groups. */
export function holderOf(id: string, shown: ReadonlySet<string>, members: View["members"] = []): string | null {
  return holders(id, members).find((h) => shown.has(h)) ?? null;
}

/** How many calls Flowmap cannot see into each box on screen makes, itself or inside. */
export function unknownOf(calls: readonly UnknownCall[] | null, v: View | null): Map<string, number> {
  const shown = new Set((v?.boxes ?? []).map((b) => b.id));
  const out = new Map<string, number>();
  for (const c of calls ?? []) {
    const h = holderOf(c.box_id, shown, v?.members);
    if (h !== null) out.set(h, (out.get(h) ?? 0) + 1);
  }
  return out;
}
