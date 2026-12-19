// Starting a use case here (design: Teaching Flowmap): from a function's box, or a function an
// unknown call is handed; the entry itself is read in Rust from the analysis on screen.
import type { Draft, StartFrom, UnknownCall, View, VisibleBox } from "../types";
import { ONE_WORD, actorsOf } from "./teach";

/** A use case being started, from the analysis of the use case on screen when it began. */
export interface Starting {
  readonly from: StartFrom;
  readonly useCase: string;
  readonly draft: Draft | null;
  readonly problem: string | null;
}

/** The start in progress while its own use case is on screen; another use case or project leaves it behind. */
export function draftFor(starting: Starting | null, useCase: string): Starting | null {
  return starting?.useCase === useCase ? starting : null;
}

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

/** What is on screen, for whether a start can begin there. */
export interface StartScreen {
  readonly view: View | null;
  readonly inSystem: boolean;
  readonly previewing: boolean;
  readonly tried: boolean;
  /** Another use case is being analyzed: the analysis on screen is not yet its. */
  readonly busy: boolean;
  /** An update is being drawn: Rust already holds the new analysis, the canvas still the old one. */
  readonly redrawing: boolean;
  /** A dropped try's or preview's diagram is still on screen, until the use case's own is drawn. */
  readonly leftover: boolean;
}

/** Whether a start can begin: on a use case's own view, with no preview, try, leftover, analysis or redraw in progress. */
export function canStartOn(s: StartScreen): boolean {
  return s.view !== null && !s.inSystem && !s.previewing && !s.tried && !s.busy && !s.redrawing && !s.leftover;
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
