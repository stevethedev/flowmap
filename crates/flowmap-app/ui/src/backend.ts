import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  Analyzed,
  CodeTarget,
  Commit,
  Comparison,
  DatumPath,
  Hit,
  LabelAt,
  Opened,
  Placed,
  Renamed,
  SavedView,
  Shown,
  SuggestedUseCase,
  Updated,
} from "./types";

// Every command takes ids, never paths (design: Security).
export const backend = {
  startup: () => invoke<Opened | null>("startup"),
  openProject: () => invoke<Opened | null>("open_project"),
  analyze: (useCase: string) => invoke<Analyzed>("analyze", { case: useCase }),
  toggle: (open: string[], id: string, opening: boolean) =>
    invoke<Shown>("toggle", { open, id, opening }),
  /** Where a box or a line is in the code: `file:line` within the source folder. */
  codePlaces: (target: CodeTarget, open: string[]) => invoke<string[]>("code_places", { target, open }),
  /** Opens the `nth` of those places in the chosen editor. */
  openCode: (target: CodeTarget, open: string[], nth: number) => invoke<void>("open_code", { target, open, nth }),
  /** The editor code opens in, and the ones Flowmap knows. */
  editors: () => invoke<{ chosen: string; known: [string, string][] }>("editors"),
  setEditor: (editor: string) => invoke<void>("set_editor", { editor }),
  /** The folder's commits, newest first, from the one checked out; fails outside a repository. */
  commits: () => invoke<Commit[]>("commits"),
  /** What differs in the use case on screen since commit `rev`, for these open boxes. */
  compare: (rev: string, open: string[]) => invoke<Comparison>("compare", { rev, open }),
  /** Boxes and data of the use case whose names hold `query`, best first. */
  search: (query: string) => invoke<Hit[]>("search", { query }),
  /** The view with every container of box `id` opened too, so it shows. */
  reveal: (open: string[], id: string) => invoke<Shown>("reveal", { open, id }),
  datumPath: (open: string[], datum: string) => invoke<DatumPath>("datum_path", { open, datum }),
  /** Names a datum on every line; an empty name gives back the code's name (Rule 2.11). */
  rename: (open: string[], datum: string, name: string) =>
    invoke<Renamed>("rename", { open, datum, name }),
  /** Use cases the open folder's code seems to have; reads the code, runs nothing. */
  suggestUseCases: () => invoke<SuggestedUseCase[]>("suggest_use_cases"),
  /** Appends a suggested use case to .flowmap/use-cases.toml and reopens the project. */
  addUseCase: (id: string) => invoke<Opened>("add_use_case", { id }),
  /** Every use case as one box, joined by the actors and tables they share. */
  systemView: () => invoke<Shown>("system_view"),
  refresh: (open: string[]) => invoke<Shown>("refresh", { open }),
  saveView: (view: SavedView) => invoke<void>("save_view", { view }),
  /** Asks where to save, in Rust; resolves to the file's name, or null if cancelled. */
  exportView: (format: "mermaid" | "svg" | "json", open: string[], boxes: Placed[], labels: LabelAt[]) =>
    invoke<string | null>("export_view", { format, open, boxes, labels }),
  /** Called after the backend re-analyzed a source change. */
  onUpdated: (f: (u: Updated) => void): Promise<UnlistenFn> =>
    listen<Updated>("flowmap://updated", (e) => f(e.payload)),
};
