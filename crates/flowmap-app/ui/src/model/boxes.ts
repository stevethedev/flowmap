import type { BoxKind, Exchange, Note, View, VisibleBox } from "../types";

/** Items grouped by a key, each group in the items' order. */
export function groupBy<T, K>(items: readonly T[], key: (item: T) => K): Map<K, T[]> {
  const groups = new Map<K, T[]>();
  for (const item of items) {
    const k = key(item);
    const group = groups.get(k);
    if (group) group.push(item);
    else groups.set(k, [item]);
  }
  return groups;
}

/** Whether a closed box of this kind shows how many functions it holds. */
const COUNTS_FUNCTIONS: Readonly<Record<BoxKind, boolean>> = {
  system: true,
  folder: true,
  group: true,
  file: true,
  usecase: false,
  function: false,
  store: false,
  actor: false,
};

export const countsFunctions = (kind: BoxKind): boolean => COUNTS_FUNCTIONS[kind];

/** What the view says about each box: its annotations, the text of its gaps, and the data on its lines. */
export interface BoxFacts {
  readonly notesOf: ReadonlyMap<string, readonly Note[]>;
  readonly gapsOf: ReadonlyMap<string, readonly string[]>;
  /** What the lines a box asks or answers carry: a box can pass a datum on without annotating it. */
  readonly linesOf: ReadonlyMap<string, readonly string[]>;
}

function linesOf(exchanges: readonly Exchange[]): Map<string, string[]> {
  const out = new Map<string, string[]>();
  for (const x of exchanges) {
    for (const end of [x.asker, x.answerer]) {
      const data = out.get(end);
      if (data) data.push(...x.given, ...x.got);
      else out.set(end, [...x.given, ...x.got]);
    }
  }
  return out;
}

export function boxFacts(view: View | null): BoxFacts {
  const gaps = groupBy(view?.gaps ?? [], (g) => g.box);
  return {
    notesOf: groupBy(view?.notes ?? [], (n) => n.box),
    gapsOf: new Map([...gaps].map(([box, list]) => [box, list.map((g) => g.text)])),
    linesOf: linesOf(view?.exchanges ?? []),
  };
}

/** The box and every box that holds it, outermost first. */
export function crumbs(id: string, boxOf: ReadonlyMap<string, VisibleBox>): VisibleBox[] {
  const out: VisibleBox[] = [];
  for (let cur = boxOf.get(id); cur; cur = cur.parent ? boxOf.get(cur.parent) : undefined) out.unshift(cur);
  return out;
}

/** A box's kind from its id, for boxes not on screen; `known` holds the ones that have been. */
export function kindOfId(id: string, known: ReadonlyMap<string, BoxKind>): BoxKind {
  if (id.startsWith("actor:")) return "actor";
  if (id.startsWith("store:")) return "store";
  if (id.startsWith("case:")) return "usecase";
  if (id.startsWith("group:")) return "group";
  if (id.includes("#")) return "function";
  if (id.endsWith("/")) return "folder";
  return known.get(id) ?? "file";
}
