import { useCallback, useEffect, useRef, useState } from "react";
import type { Changes } from "../layout";

/** How long what a save changed stays marked; the CSS pulse fades within it. */
const PULSE_MS = 4000;

/** What the last save changed, for a few seconds (design: Live updates). */
export function useChangePulse(): { readonly changed: Changes | null; readonly pulse: (c: Changes) => void } {
  const [changed, setChanged] = useState<Changes | null>(null);
  const timer = useRef<number | undefined>(undefined);
  const pulse = useCallback((c: Changes) => {
    window.clearTimeout(timer.current);
    setChanged(c.boxes.size + c.exchanges.size > 0 ? c : null);
    timer.current = window.setTimeout(() => {
      setChanged(null);
    }, PULSE_MS);
  }, []);
  useEffect(
    () => (): void => {
      window.clearTimeout(timer.current);
    },
    [],
  );
  return { changed, pulse };
}
