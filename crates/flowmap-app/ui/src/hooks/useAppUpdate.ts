import { useCallback, useEffect, useRef, useState } from "react";
import type { Status } from "../components/StatusStrip";
import type { UpdateOffer } from "../types";

export type UpdateState =
  | { readonly status: "idle" }
  | { readonly status: "checking" }
  /** Checked, and this is the newest version. */
  | { readonly status: "current" }
  | { readonly status: "available"; readonly update: UpdateOffer }
  /** `percent` is 0 to 100, or null while the download's size is unknown. */
  | { readonly status: "installing"; readonly update: UpdateOffer; readonly percent: number | null }
  /** `update` is set when the install failed (it can be tried again), unset when the check failed. */
  | { readonly status: "failed"; readonly message: string; readonly update?: UpdateOffer };

/** What the hook asks the backend: `backend`'s calls, given so tests can stand in. */
export interface UpdateApi {
  readonly check: () => Promise<UpdateOffer | null>;
  /** Installs and restarts; resolves only if that fails. */
  readonly install: (onProgress: (percent: number | null) => void) => Promise<unknown>;
}

/** The first automatic check: soon after launch, but not during the first analysis. */
export const FIRST_CHECK_MS = 10_000;
export const CHECK_EVERY_MS = 6 * 60 * 60_000;

export interface AppUpdate {
  readonly state: UpdateState;
  /** Checks now, and reports a failure. */
  readonly check: () => void;
  /** Downloads and installs the update on offer, then restarts. */
  readonly install: () => void;
}

/** What a check someone asked for has to say; `done` once the check has answered. */
export interface CheckReport {
  readonly status: Status;
  readonly done: boolean;
}

/**
 * What the status strip says about a check someone asked for, at `state`. Null when there is nothing
 * to say (an install's own state is the banner's).
 */
export function checkReport(state: UpdateState, version: string): CheckReport | null {
  switch (state.status) {
    case "checking":
      return { status: { text: "Checking for updates…", tone: "info" }, done: false };
    case "current":
      return { status: { text: `Flowmap ${version} is the newest version`, tone: "info" }, done: true };
    case "available":
      return { status: { text: `Flowmap ${state.update.version} is available`, tone: "info" }, done: true };
    case "failed":
      return state.update ? null : { status: { text: state.message, tone: "error" }, done: true };
    default:
      return null;
  }
}

/** What went wrong, in words. */
function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * In-app updates: looks for a newer release shortly after launch and every few hours while
 * `autoCheck` is on, and when asked. A failed automatic check says nothing (the network may simply
 * be down); a failed check someone asked for, or a failed install, is reported.
 */
export function useAppUpdate(api: UpdateApi, autoCheck: boolean): AppUpdate {
  const [state, setState] = useState<UpdateState>({ status: "idle" });
  // Separate flags: a check never interrupts an install (its answer is dropped), and an install is
  // not held up by a check that happens to be on its way.
  const checking = useRef(false);
  const installing = useRef(false);
  // Someone asked during the check on its way: report its failure too.
  const asked = useRef(false);
  const { check: ask, install: put } = api;

  const run = useCallback(
    (manual: boolean): void => {
      if (installing.current) return;
      if (manual) {
        asked.current = true;
        setState({ status: "checking" });
      }
      if (checking.current) return; // the check on its way answers this one
      checking.current = true;
      ask().then(
        (update) => {
          checking.current = false;
          asked.current = false;
          if (!installing.current) setState(update ? { status: "available", update } : { status: "current" });
        },
        (e: unknown) => {
          checking.current = false;
          const report = asked.current;
          asked.current = false;
          if (report && !installing.current) setState({ status: "failed", message: `Couldn't check for updates: ${messageOf(e)}` });
        },
      );
    },
    [ask],
  );

  useEffect(() => {
    if (!autoCheck) return;
    const first = window.setTimeout(() => {
      run(false);
    }, FIRST_CHECK_MS);
    const every = window.setInterval(() => {
      run(false);
    }, CHECK_EVERY_MS);
    return (): void => {
      window.clearTimeout(first);
      window.clearInterval(every);
    };
  }, [autoCheck, run]);

  const install = (): void => {
    const update = state.status === "available" || state.status === "failed" ? state.update : undefined;
    if (!update || installing.current) return;
    installing.current = true;
    setState({ status: "installing", update, percent: 0 });
    put((percent) => {
      setState({ status: "installing", update, percent });
    }).then(
      // Installing restarts Flowmap, so an answer at all means it did not.
      () => {
        installing.current = false;
        setState({ status: "failed", message: "The update didn't install.", update });
      },
      (e: unknown) => {
        installing.current = false;
        setState({ status: "failed", message: `The update didn't install: ${messageOf(e)}`, update });
      },
    );
  };

  return {
    state,
    check: (): void => {
      run(true);
    },
    install,
  };
}
