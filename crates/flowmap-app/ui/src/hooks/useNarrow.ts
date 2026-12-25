import { useEffect, useState } from "react";

/**
 * The width at and below which the toolbar folds search, the modes and Export away (bars.css): just above
 * it the start column holds the use case with its ⋯ and attention buttons beside search and the actions
 * (bars.test.ts).
 */
export const NARROW = "(max-width: 960px)";

/** Whether the window is narrow, kept up to date as it resizes. False where the webview cannot tell. */
export function useNarrow(): boolean {
  const [narrow, setNarrow] = useState(() => typeof window.matchMedia === "function" && window.matchMedia(NARROW).matches);
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const media = window.matchMedia(NARROW);
    const onChange = (): void => {
      setNarrow(media.matches);
    };
    onChange();
    media.addEventListener("change", onChange);
    return (): void => {
      media.removeEventListener("change", onChange);
    };
  }, []);
  return narrow;
}
