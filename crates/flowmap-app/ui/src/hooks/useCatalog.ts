import { useCallback, useEffect, useRef, useState } from "react";
import type { CatalogList } from "../types";

/**
 * The catalog panel's list (design: Teaching Flowmap): undefined while it is read, null when
 * it could not be. `projectKey` changes when another project opens: the old list goes, and a
 * read started for the old project is dropped when it lands.
 */
export function useCatalog(
  read: () => Promise<CatalogList>,
  projectKey: number,
): { list: CatalogList | null | undefined; refresh: () => void } {
  const [list, setList] = useState<CatalogList | null | undefined>(undefined);
  const current = useRef(projectKey);
  useEffect(() => {
    current.current = projectKey;
    setList(undefined);
  }, [projectKey]);
  const refresh = useCallback((): void => {
    const asked = current.current;
    setList(undefined);
    read().then(
      (l) => {
        if (current.current === asked) setList(l);
      },
      () => {
        if (current.current === asked) setList(null);
      },
    );
  }, [read]);
  return { list, refresh };
}
