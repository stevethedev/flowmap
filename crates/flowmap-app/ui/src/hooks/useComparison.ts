import { useEffect, useRef, useState } from "react";
import { backend } from "../backend";
import { sinceOf, type Since } from "../model/since";
import type { Commit, Opened, View } from "../types";

export interface Comparing {
  /** The folder's commits, newest first; empty outside a repository. */
  readonly commits: readonly Commit[];
  /** The commit chosen to compare with, or "" for none. */
  readonly sinceId: string;
  readonly setSinceId: (id: string) => void;
  /** What differs from it in the view on screen. */
  readonly since: Since | null;
}

/**
 * Comparing the view on screen with an earlier commit (design: Comparing commits). The
 * comparison follows the view: each open, close or re-analysis asks again.
 */
export function useComparison(
  project: Opened | null,
  view: View | null,
  open: readonly string[],
  comparable: boolean,
  onError: (e: unknown) => void,
): Comparing {
  const [commits, setCommits] = useState<readonly Commit[]>([]);
  const [sinceId, setSinceId] = useState("");
  const [since, setSince] = useState<Since | null>(null);
  const report = useRef(onError);
  report.current = onError;

  useEffect(() => {
    setSinceId("");
    setCommits([]);
    if (!project) return;
    backend.commits().then(setCommits, () => {
      setCommits([]);
    });
  }, [project]);

  useEffect(() => {
    const commit = commits.find((c) => c.id === sinceId);
    if (!commit || !view || !comparable) {
      setSince(null);
      return;
    }
    let live = true;
    backend.compare(commit.id, open).then(
      (cmp) => {
        if (live) setSince(sinceOf(commit, cmp));
      },
      (e: unknown) => {
        if (!live) return;
        setSince(null);
        setSinceId("");
        report.current(e);
      },
    );
    return (): void => {
      live = false;
    };
  }, [sinceId, commits, view, open, comparable]);

  return { commits, sinceId, setSinceId, since };
}
