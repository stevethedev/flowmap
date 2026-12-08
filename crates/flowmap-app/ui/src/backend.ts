import { invoke } from "@tauri-apps/api/core";
import type { Analyzed, DatumPath, Opened, Shown } from "./types";

// Every command takes ids, never paths (design: Security).
export const backend = {
  startup: () => invoke<Opened | null>("startup"),
  openProject: () => invoke<Opened | null>("open_project"),
  analyze: (useCase: string) => invoke<Analyzed>("analyze", { case: useCase }),
  toggle: (open: string[], id: string, opening: boolean) =>
    invoke<Shown>("toggle", { open, id, opening }),
  datumPath: (open: string[], datum: string) => invoke<DatumPath>("datum_path", { open, datum }),
};
