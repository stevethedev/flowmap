import { useCallback, useEffect, useRef, useState } from "react";
import type { SuggestedUseCase } from "../types";

/**
 * Find use cases' list (design: Teaching Flowmap): null while it is first read. Only the newest read
 * lands; one overtaken by a newer read, or started before `projectKey` changed (another folder opened),
 * is dropped, and the old folder's list is never shown for the new one.
 *
 * `find(keep)` reads the list: with `keep`, the list on screen stays until the new one lands (a read
 * again after a settings change). It resolves true when its list landed and false when it was dropped,
 * and rejects with the error only while it is still the newest read. A `find` from before another folder
 * opened does nothing and resolves false.
 */
export function useSuggestions(
  read: () => Promise<SuggestedUseCase[]>,
  projectKey: number,
): { list: SuggestedUseCase[] | null; find: (keep: boolean) => Promise<boolean> } {
  const [held, setHeld] = useState<{ key: number; list: SuggestedUseCase[] | null }>({ key: projectKey, list: null });
  const latest = useRef(0);
  const keyNow = useRef(projectKey);
  useEffect(() => {
    keyNow.current = projectKey;
    latest.current += 1;
  }, [projectKey]);
  const find = useCallback(
    async (keep: boolean): Promise<boolean> => {
      const key = projectKey;
      // Asked for the folder before: the open one's read and list are left alone.
      if (keyNow.current !== key) return false;
      latest.current += 1;
      const asked = latest.current;
      const current = (): boolean => latest.current === asked && keyNow.current === key;
      if (!keep) setHeld({ key, list: null });
      try {
        const list = await read();
        if (!current()) return false;
        setHeld({ key, list });
        return true;
      } catch (e) {
        if (!current()) return false;
        throw e;
      }
    },
    [read, projectKey],
  );
  return { list: held.key === projectKey ? held.list : null, find };
}
