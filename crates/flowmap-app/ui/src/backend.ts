import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  Analyzed,
  CatalogList,
  CodeTarget,
  Commit,
  Comparison,
  DatumPath,
  Draft,
  Health,
  Hit,
  Key,
  Line,
  Opened,
  Placed,
  Preview,
  Provenance,
  Ranked,
  Reach,
  Renamed,
  Repoint,
  SavedView,
  Shown,
  StartFrom,
  Started,
  SuggestedUseCase,
  Teach,
  Toggle,
  UnknownCall,
  Updated,
  UpdateOffer,
  UpdateProgress,
  UpdateSettings,
  GroupProblem,
  GroupDraft,
  GroupEdit,
} from "./types";

/** The editor code opens in, and the ones Flowmap knows, as `[id, name]`. */
export interface Editors {
  readonly chosen: string;
  readonly known: readonly (readonly [string, string])[];
}

// Every command takes ids, never paths (design: Security).
export const backend = {
  startup: (): Promise<Opened | null> => invoke<Opened | null>("startup"),
  openProject: (): Promise<Opened | null> => invoke<Opened | null>("open_project"),
  analyze: (useCase: string): Promise<Analyzed> => invoke<Analyzed>("analyze", { case: useCase }),
  toggle: (open: readonly string[], id: string, opening: boolean): Promise<Shown> => invoke<Shown>("toggle", { open, id, opening }),
  /** Where a box or a line is in the code: `file:line` within the source folder. */
  codePlaces: (target: CodeTarget, open: readonly string[]): Promise<string[]> => invoke<string[]>("code_places", { target, open }),
  /** Opens the `nth` of those places in the chosen editor. */
  openCode: (target: CodeTarget, open: readonly string[], nth: number): Promise<null> => invoke<null>("open_code", { target, open, nth }),
  /** The editor code opens in, and the ones Flowmap knows. */
  editors: (): Promise<Editors> => invoke<Editors>("editors"),
  setEditor: (editor: string): Promise<null> => invoke<null>("set_editor", { editor }),
  /** The folder's commits, newest first, from the one checked out; fails outside a repository. */
  commits: (): Promise<Commit[]> => invoke<Commit[]>("commits"),
  /** What differs in the use case on screen since commit `rev`, for these open boxes. */
  compare: (rev: string, open: readonly string[]): Promise<Comparison> => invoke<Comparison>("compare", { rev, open }),
  /** Calls in the use case on screen that leave the workspace with no catalog entry (design: Teaching Flowmap). */
  unknownCalls: (): Promise<UnknownCall[]> => invoke<UnknownCall[]>("unknown_calls"),
  /** The catalog text an entry is written as, after a comment naming `site`. */
  entryToml: (entry: Teach, site: string): Promise<string> => invoke<string>("entry_toml", { entry, site }),
  /** The use case on screen with the entry `toml` holds, against it without; nothing is written. */
  previewEntry: (toml: string, site: string, origin: Key, open: readonly string[]): Promise<Preview> =>
    invoke<Preview>("preview_entry", { toml, site, origin, open }),
  /** For each key, the unknown calls across every use case an entry with it would cover. */
  keyReach: (keys: Key[]): Promise<Reach[]> => invoke<Reach[]>("key_reach", { keys }),
  /** Writes the entry to `.flowmap/catalog.toml`; the use case on screen re-runs. True when an update will redraw the diagram: that run's, or a run that took over. */
  saveEntry: (toml: string, site: string): Promise<boolean> => invoke<boolean>("save_entry", { toml, site }),
  /** What no longer holds of the project's groups in `.flowmap/groups.toml`; nothing is changed. */
  groupProblems: (): Promise<GroupProblem[]> => invoke<GroupProblem[]>("group_problems"),
  /** What the group panel lists for `parent`, a box on screen (the system or a folder), editing group box `group` when named. */
  groupDraft: (parent: string, group: string | null): Promise<GroupDraft> => invoke<GroupDraft>("group_draft", { parent, group }),
  /** Writes the group to `.flowmap/groups.toml`; the diagram is drawn again with it. True when an update will redraw it. */
  saveGroup: (edit: GroupEdit): Promise<boolean> => invoke<boolean>("save_group", { edit }),
  /** Takes group box `group` out of `.flowmap/groups.toml`; as `saveGroup`, true when an update will redraw. */
  removeGroup: (group: string): Promise<boolean> => invoke<boolean>("remove_group", { group }),
  /** The project's catalog entries and Flowmap's own, each with its use across every use case. */
  catalogEntries: (): Promise<CatalogList> => invoke<CatalogList>("catalog_entries"),
  /** Removes the project's entry `kind` number `index`, if it still reads as `expect` (its row's `text`). */
  removeEntry: (kind: string, index: number, expect: string): Promise<null> => invoke<null>("remove_entry", { kind, index, expect }),
  /** Puts the entry `toml` holds in place of the project's entry `kind` number `index`; as `saveEntry`, true when the re-run redraws. */
  replaceEntry: (kind: string, index: number, expect: string, toml: string, site: string): Promise<boolean> =>
    invoke<boolean>("replace_entry", { kind, index, expect, toml, site }),
  /** The catalog entries behind a box or a line on screen. */
  provenance: (target: CodeTarget, open: readonly string[]): Promise<Provenance[]> => invoke<Provenance[]>("provenance", { target, open }),
  /** Boxes and data of the use case whose names hold `query`, best first. */
  search: (query: string): Promise<Hit[]> => invoke<Hit[]>("search", { query }),
  /** The view with every container of box `id` opened too, so it shows. */
  reveal: (open: readonly string[], id: string): Promise<Shown> => invoke<Shown>("reveal", { open, id }),
  datumPath: (open: readonly string[], datum: string): Promise<DatumPath> => invoke<DatumPath>("datum_path", { open, datum }),
  /** Names a datum on every line; an empty name gives back the code's name (Rule 2.11). */
  rename: (open: readonly string[], datum: string, name: string): Promise<Renamed> => invoke<Renamed>("rename", { open, datum, name }),
  /** Use cases the open folder's code seems to have; reads the code, runs nothing. */
  suggestUseCases: (): Promise<SuggestedUseCase[]> => invoke<SuggestedUseCase[]>("suggest_use_cases"),
  /** Appends several suggested use cases in one write and reopens the project. */
  addUseCases: (ids: readonly string[]): Promise<Opened> => invoke<Opened>("add_use_cases", { ids }),
  /** The use case that would start there (design: Teaching Flowmap); `from` names a box or a call, never a path. */
  draftUseCase: (from: StartFrom): Promise<Draft> => invoke<Draft>("draft_use_case", { from }),
  /** `expect` is the draft the person saw: Rust adds nothing when the call now drafts another. */
  startUseCase: (from: StartFrom, expect: Draft, title: string, actor: string): Promise<Started> =>
    invoke<Started>("start_use_case", { from, expect, title, actor }),
  renameUseCase: (id: string, title: string): Promise<Opened> => invoke<Opened>("rename_use_case", { id, title }),
  removeUseCase: (id: string): Promise<Opened> => invoke<Opened>("remove_use_case", { id }),
  /** Whether each use case still finds its code (design: Teaching Flowmap, Upkeep). */
  checkUseCases: (): Promise<Health[]> => invoke<Health[]>("check_use_cases"),
  /** A repair's diagram, named by its key (`repairKey`): Rust finds the candidate it points at in its own check. */
  tryRepair: (id: string, open: readonly string[], toggle: Toggle | null): Promise<Shown> =>
    invoke<Shown>("try_repair", { id, open, toggle }),
  repointUseCase: (useCase: string, to: Repoint): Promise<Opened> => invoke<Opened>("repoint_use_case", { case: useCase, to }),
  declineKeySite: (useCase: string): Promise<null> => invoke<null>("decline_key_site", { case: useCase }),
  /**
   * A suggestion's diagram before it is added, a throwaway Tier 1 run kept while it is tried. With a
   * `toggle`, Rust opens or closes that box in the try's own tree, as `toggle` does for a use case.
   */
  trySuggestion: (id: string, open: readonly string[], toggle: Toggle | null): Promise<Shown> =>
    invoke<Shown>("try_suggestion", { id, open, toggle }),
  stopTrying: (): Promise<null> => invoke<null>("stop_trying"),
  /** Runs every suggestion in the background, each one's reach sent as it is done. */
  rankSuggestions: (onRank: (r: Ranked) => void): Promise<null> => {
    const channel = new Channel<Ranked>();
    channel.onmessage = onRank;
    return invoke<null>("rank_suggestions", { onRank: channel });
  },
  stopRanking: (): Promise<null> => invoke<null>("stop_ranking"),
  /** Every use case as one box, joined by the actors and tables they share. */
  systemView: (): Promise<Shown> => invoke<Shown>("system_view"),
  refresh: (open: readonly string[]): Promise<Shown> => invoke<Shown>("refresh", { open }),
  saveView: (view: SavedView): Promise<null> => invoke<null>("save_view", { view }),
  /** Asks where to save, in Rust; resolves to the file's name, or null if cancelled. */
  exportView: (format: "mermaid" | "svg" | "json", open: readonly string[], boxes: Placed[], lines: Line[]): Promise<string | null> =>
    invoke<string | null>("export_view", { format, open, boxes, lines }),
  /** The running version, and whether Flowmap looks for updates by itself. */
  updateSettings: (): Promise<UpdateSettings> => invoke<UpdateSettings>("update_settings"),
  setUpdateCheck: (on: boolean): Promise<null> => invoke<null>("set_update_check", { on }),
  /** A newer published release, or null when this is the newest. */
  checkUpdate: (): Promise<UpdateOffer | null> => invoke<UpdateOffer | null>("check_update"),
  /** Downloads, verifies and installs `version`, the one on offer, then restarts; resolves only if that fails. */
  installUpdate: (version: string, onProgress: (percent: number | null) => void): Promise<null> => {
    const progress = new Channel<UpdateProgress>();
    progress.onmessage = (p): void => {
      onProgress(p.percent);
    };
    return invoke<null>("install_update", { version, progress });
  },
  /** Called when a `.flowmap/*.toml` file changed and the project's settings were read again. */
  onProject: (f: (p: Opened) => void): Promise<UnlistenFn> =>
    listen<Opened>("flowmap://project", (e) => {
      f(e.payload);
    }),
  /** Called when source files changed, before any re-analysis: what was checked may be out of date. */
  onSources: (f: () => void): Promise<UnlistenFn> =>
    listen<null>("flowmap://sources", () => {
      f();
    }),
  /** Called after the backend re-analyzed a source change. */
  onUpdated: (f: (u: Updated) => void): Promise<UnlistenFn> =>
    listen<Updated>("flowmap://updated", (e) => {
      f(e.payload);
    }),
};
