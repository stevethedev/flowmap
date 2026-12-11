import type { DatumPath } from "../types";

/** What the inspector shows: a box, an exchange, or nothing. */
export type Selection = { readonly kind: "box"; readonly id: string } | { readonly kind: "exchange"; readonly id: number } | null;

/** The datum being traced, and what it is made from and becomes. */
export interface Trace {
  readonly datum: string;
  readonly path: DatumPath;
}

/** How a datum draws: the traced one red, its path bold, the rest plain or faded. */
export type Mark = "datum" | "path" | "plain" | "faded";

export function markOf(trace: Trace | null, datum: string): Mark {
  if (!trace) return "plain";
  if (datum === trace.datum) return "datum";
  if (trace.path.upstream.includes(datum) || trace.path.downstream.includes(datum)) return "path";
  return "faded";
}

/** The strongest mark among the data a line carries; faded only while something is traced. */
export function strongest(marks: readonly Mark[], tracing: boolean): Mark {
  if (marks.includes("datum")) return "datum";
  if (marks.includes("path")) return "path";
  return tracing ? "faded" : "plain";
}
