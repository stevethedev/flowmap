import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Analyzed, DatumPath, Opened, SavedView, Shown, Updated } from "./types";

// Every command takes ids, never paths (design: Security).
export const backend = {
  startup: () => invoke<Opened | null>("startup"),
  openProject: () => invoke<Opened | null>("open_project"),
  analyze: (useCase: string) => invoke<Analyzed>("analyze", { case: useCase }),
  toggle: (open: string[], id: string, opening: boolean) =>
    invoke<Shown>("toggle", { open, id, opening }),
  datumPath: (open: string[], datum: string) => invoke<DatumPath>("datum_path", { open, datum }),
  refresh: (open: string[]) => invoke<Shown>("refresh", { open }),
  saveView: (view: SavedView) => invoke<void>("save_view", { view }),
  /** Called after the backend re-analyzed a source change. */
  onUpdated: (f: (u: Updated) => void): Promise<UnlistenFn> =>
    listen<Updated>("flowmap://updated", (e) => f(e.payload)),
};
