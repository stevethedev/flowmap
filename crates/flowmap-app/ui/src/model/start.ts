// Starting a use case here (design: Teaching Flowmap): from a function's box, or a function an
// unknown call is handed; the entry itself is read in Rust from the analysis on screen.
import type { StartFrom, UnknownCall, View, VisibleBox } from "../types";
import { ONE_WORD, actorsOf } from "./teach";

/** Who usually starts a use case, offered beside the actors the view already names. */
const USUAL = ["Client", "Host", "Queue", "Scheduler", "User"];

/** The actors to offer, sorted, each once. */
export function actorChoices(v: View | null): string[] {
  return [...new Set([...actorsOf(v), ...USUAL])].sort();
}

/** Whether a use case can start at `b`: only a function's box is an entry. */
export function canStart(b: VisibleBox | undefined): boolean {
  return b?.kind === "function";
}

/** Each function `call` is handed, as a place to start from: the call by its line and narrowest key, since a line can hold two. */
export function startsOf(call: UnknownCall): { from: Extract<StartFrom, { kind: "call" }>; label: string }[] {
  const key = call.keys.at(0);
  if (!key) return [];
  return call.starts.map((s) => ({
    from: { kind: "call", site: call.site, key, arg: s.arg },
    label: call.starts.length === 1 ? "Start here" : `Start from argument ${String(s.arg + 1)}`,
  }));
}

/** Why the use case cannot be added yet, or null. */
export function startProblem(title: string, actor: string): string | null {
  if (title.trim() === "") return "Give it a title.";
  if (!ONE_WORD.test(actor.trim())) return "Name who starts it, in one word: Queue, Client.";
  return null;
}

/** The use case to show once one is removed: the one on screen if it is still there, else the first left. */
export function afterRemoving(cases: readonly { id: string }[], current: string): string | null {
  if (cases.some((c) => c.id === current)) return current;
  return cases.at(0)?.id ?? null;
}
