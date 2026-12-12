import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { HOVER_MS, focusOf, type Focus } from "../model/motion";
import type { View } from "../types";

/** The hovered box's focus, for the boxes and lines that dim outside it; null when nothing is hovered. */
export const FocusContext = createContext<Focus | null>(null);

export function useFocus(): Focus | null {
  return useContext(FocusContext);
}

/**
 * Hover focus: a box under the pointer for HOVER_MS dims the rest of the view. One timer for
 * entering and leaving, so moving from box to box changes the focus once, without a flash of
 * the whole view between.
 */
export function useHoverFocus(view: View): { focus: Focus | null; enter: (id: string) => void; leave: () => void } {
  const [focus, setFocus] = useState<Focus | null>(null);
  const timer = useRef<number | undefined>(undefined);
  const viewRef = useRef(view);
  viewRef.current = view;
  useEffect(
    () => (): void => {
      window.clearTimeout(timer.current);
    },
    [],
  );
  // A new view: the old focus names boxes that may be gone.
  useEffect(() => {
    window.clearTimeout(timer.current);
    setFocus(null);
  }, [view]);
  const enter = useCallback((id: string): void => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      setFocus(focusOf(viewRef.current, id));
    }, HOVER_MS);
  }, []);
  const leave = useCallback((): void => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      setFocus(null);
    }, HOVER_MS);
  }, []);
  return { focus, enter, leave };
}
