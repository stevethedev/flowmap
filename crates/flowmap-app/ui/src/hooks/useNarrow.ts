import { useEffect, useState } from "react";

/** The width at and below which the toolbar folds search, the modes and Export away, and the side panel floats (bars.css). */
export const NARROW = "(max-width: 720px)";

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
