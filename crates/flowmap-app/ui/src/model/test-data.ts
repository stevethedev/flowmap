// Builders for the tests: a value of each type with every field filled, then overrides.
import type { Commit, Comparison, Exchange, Note, View, VisibleBox } from "../types";

export const box = (id: string, over: Partial<VisibleBox> = {}): VisibleBox => ({
  id,
  kind: "function",
  label: id,
  parent: null,
  open: false,
  children: 0,
  note: null,
  functions: 0,
  ...over,
});

export const exchange = (id: number, asker: string, answerer: string, over: Partial<Exchange> = {}): Exchange => ({
  id,
  asker,
  answerer,
  given: [],
  got: [],
  when: null,
  ...over,
});

export const note = (box: string, verb: Note["verb"], data: string[], from: string[] = []): Note => ({ box, verb, data, from });

export const view = (over: Partial<View> = {}): View => ({
  actors: [],
  boxes: [],
  exchanges: [],
  notes: [],
  gaps: [],
  parts: [],
  names: [],
  members: [],
  ...over,
});

export const commit = (id: string, title = "a commit"): Commit => ({ id, short: id.slice(0, 7), title, author: "someone", time: 0n });

export const comparison = (over: Partial<Comparison> = {}): Comparison => ({
  boxes: [],
  exchanges: [],
  changed: [],
  inside: [],
  ...over,
});
