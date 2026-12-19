// The catalog panel (design: Teaching Flowmap): the project's entries by package with how
// much each is used, Flowmap's own apart, and an entry turned back into Teach's form to edit.
import type { CatalogRow, CatalogUse, Provenance, Teach, UnknownCall } from "../types";
import { plural } from "./since";
import type { TeachForm } from "./teach";

/** A project entry no use case applied. Only once every use case ran, and only for kinds the walk counts. */
export function isStale(u: CatalogUse, complete: boolean): boolean {
  return complete && !u.row.builtin && u.calls === 0;
}

/** How much an entry is used, in a few words. */
export function useLabel(u: CatalogUse, complete: boolean): string {
  if (u.calls === null || u.use_cases === null) return "Not counted";
  if (u.calls === 0) {
    if (isStale(u, complete)) return "Stale: no call in any use case";
    return complete ? "No call in any use case" : "No call in the use cases that ran";
  }
  return `${plural(u.calls, "call", "calls")} · ${plural(u.use_cases, "use case", "use cases")}`;
}

/**
 * What an entry is called: its function, or for a mutator (no module or function) the
 * methods its TOML lists, so two mutators read apart.
 */
export function entryName(row: CatalogRow): string {
  if (row.function !== "") return row.function;
  const list = /methods\s*=\s*\[([^\]]*)\]/.exec(row.text)?.[1] ?? "";
  const methods = [...list.matchAll(/(["'])(.*?)\1/g)].map((m) => m[2]);
  return methods.length > 0 ? `${row.kind} ${methods.join(", ")}` : row.kind;
}

export type CatalogFilter = "all" | "stale" | "dismissed";

export interface PackageGroup {
  readonly module: string;
  readonly entries: readonly CatalogUse[];
}

function byPackage(entries: readonly CatalogUse[]): PackageGroup[] {
  const map = new Map<string, CatalogUse[]>();
  for (const e of entries) map.set(e.row.module, [...(map.get(e.row.module) ?? []), e]);
  return [...map].sort(([a], [b]) => a.localeCompare(b)).map(([module, list]) => ({ module, entries: list }));
}

/** The entries the filter keeps, the project's and the built-in ones apart, each by package. */
export function groups(
  entries: readonly CatalogUse[],
  complete: boolean,
  filter: CatalogFilter,
): { ours: PackageGroup[]; builtin: PackageGroup[] } {
  const kept = entries.filter((e) => (filter === "stale" ? isStale(e, complete) : filter === "dismissed" ? e.row.kind === "ignore" : true));
  return { ours: byPackage(kept.filter((e) => !e.row.builtin)), builtin: byPackage(kept.filter((e) => e.row.builtin)) };
}

/** The call an entry was taught at, from the comment Teach writes above it; "" when it has none. */
export function siteOf(row: CatalogRow): string {
  return /^# Taught at (\S+)/m.exec(row.text)?.[1] ?? "";
}

/** Teach's form for an entry, so the same choices make it again. */
export function formOf(teach: Teach): TeachForm {
  const key = { module: teach.module, function: teach.function };
  switch (teach.kind) {
    case "sink":
      return {
        effect: "sends",
        actor: teach.actor ?? "",
        ownActor: teach.actor === null,
        arg: teach.payload,
        key,
        targetArg: teach.target_arg,
        repeatArg: teach.repeat_arg,
      };
    case "exchange":
      return { effect: "asks", actor: teach.actor, arg: null, key };
    case "callback":
      return { effect: "runs", actor: "", arg: null, key };
    case "entry_point":
      return { effect: "registers", actor: teach.actor, arg: teach.handler, title: teach.title, key };
    case "fluent":
      return { effect: "chains", actor: "", arg: null, key };
    case "ignore":
      return { effect: "nothing", actor: "", arg: null, key };
  }
}

/** Arguments offered by place when no call is at hand: at least three, and the one sent or registered. */
const ARGS = 3;
/** At most one per index the core's catalog accepts (`MAX_ARG`, 64): a larger index fails `entryOf`'s range check. */
const MAX_ARGS = 65;

/** A call for Teach's panel to edit an entry by: its own key, its arguments by place. */
export function callOf(row: CatalogRow): UnknownCall {
  const sent = row.teach?.kind === "sink" ? row.teach.payload + 1 : row.teach?.kind === "entry_point" ? row.teach.handler + 1 : 0;
  return {
    site: siteOf(row),
    box_id: "",
    keys: [{ module: row.module, function: row.function }],
    callee: `${row.module} ${row.function}`,
    args: Array.from({ length: Math.max(ARGS, Math.min(sent, MAX_ARGS)) }, (_, i) => `argument ${String(i + 1)}`),
    starts: [],
  };
}

/** The Inspector's line for an entry behind what is selected. */
export function provenanceLine(p: Provenance): string {
  return `${p.hit.kind} ${p.hit.module} ${p.hit.function} (${p.builtin ? "built in" : "this project"})`;
}
