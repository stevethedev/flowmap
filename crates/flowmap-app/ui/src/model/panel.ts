// The side panel's width and whether it is shown, kept per user in the webview's storage, never in the repo.

/** The side panel's narrowest and widest, in CSS pixels, and where it starts. */
export const PANEL = { min: 260, max: 640, start: 360, step: 16 } as const;

/** What is kept between visits. */
export interface PanelState {
  readonly width: number;
  readonly shown: boolean;
}

/** Where the state is kept in the webview's local storage. */
export const PANEL_KEY = "flowmap.panel";

export function clampWidth(w: number): number {
  return Math.round(Math.min(PANEL.max, Math.max(PANEL.min, w)));
}

/** Saved state, or the start for anything else: storage is read as untrusted text. */
export function readPanel(saved: string | null): PanelState {
  const start: PanelState = { width: PANEL.start, shown: true };
  if (saved === null) return start;
  try {
    const v: unknown = JSON.parse(saved);
    if (typeof v !== "object" || v === null) return start;
    const width = "width" in v && typeof v.width === "number" && Number.isFinite(v.width) ? clampWidth(v.width) : start.width;
    const shown = "shown" in v && typeof v.shown === "boolean" ? v.shown : start.shown;
    return { width, shown };
  } catch {
    return start;
  }
}

/**
 * The width after a key on the separator (WAI-ARIA window splitter), or null for other keys.
 * The panel is on the right, so Left widens it and Right narrows it; Home and End go to the ends.
 */
export function widthForKey(width: number, key: string): number | null {
  switch (key) {
    case "ArrowLeft":
      return clampWidth(width + PANEL.step);
    case "ArrowRight":
      return clampWidth(width - PANEL.step);
    case "Home":
      return PANEL.min;
    case "End":
      return PANEL.max;
    default:
      return null;
  }
}

/** The width while dragging: the panel grows as the pointer moves left of where it started. */
export function widthForDrag(startWidth: number, startX: number, x: number): number {
  return clampWidth(startWidth + startX - x);
}
