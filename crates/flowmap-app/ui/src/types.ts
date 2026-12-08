// Mirrors crates/flowmap-core/src/view.rs and crates/flowmap-app/src/lib.rs.

export type BoxKind = "actor" | "system" | "folder" | "file" | "function" | "store";

export interface VisibleBox {
  id: string;
  kind: BoxKind;
  label: string;
  parent: string | null;
  open: boolean;
  children: number;
  functions: number;
}

export interface Exchange {
  id: number;
  asker: string;
  answerer: string;
  given: string[];
  got: string[];
}

export interface Note {
  box: string;
  verb: "reads" | "creates" | "updates" | "delivers";
  data: string[];
  from: string[];
}

export interface Gap {
  box: string;
  text: string;
}

export interface Name {
  datum: string;
  locals: [string, string][];
}

export interface View {
  actors: string[];
  boxes: VisibleBox[];
  exchanges: Exchange[];
  notes: Note[];
  gaps: Gap[];
  parts: [string, string][];
  names: Name[];
}

export interface UseCaseSummary {
  id: string;
  title: string;
  entry: string;
  actor: string;
}

export interface Opened {
  name: string;
  cases: UseCaseSummary[];
  problem: string | null;
}

export interface Analyzed {
  tier: 1 | 2;
  millis: number;
  open: string[];
  view: View;
}

export interface Shown {
  open: string[];
  view: View;
}

export interface DatumPath {
  upstream: string[];
  downstream: string[];
}
