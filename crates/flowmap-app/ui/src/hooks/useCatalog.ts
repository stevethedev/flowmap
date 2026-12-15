import { useCallback, useEffect, useRef, useState } from "react";
import type { CatalogList } from "../types";

/**
 * The catalog panel's list (design: Teaching Flowmap): undefined while it is read, null when
 * it could not be. Only the latest read lands: one overtaken by a newer read, or started for
 * the project before `projectKey` changed (another project opened, and the old list goes), is dropped.
 */
export function useCatalog(
  read: () => Promise<CatalogList>,
  projectKey: number,
): { list: CatalogList | null | undefined; refresh: () => void } {
  const [list, setList] = useState<CatalogList | null | undefined>(undefined);
  const latest = useRef(0);
  useEffect(() => {
    latest.current += 1;
    setList(undefined);
  }, [projectKey]);
  const refresh = useCallback((): void => {
    latest.current += 1;
    const asked = latest.current;
    setList(undefined);
    read().then(
      (l) => {
        if (latest.current === asked) setList(l);
      },
      () => {
        if (latest.current === asked) setList(null);
      },
    );
  }, [read]);
  return { list, refresh };
}
