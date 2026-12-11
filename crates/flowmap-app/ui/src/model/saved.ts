import type { Selection } from "./selection";

/** Where the diagram's camera was. */
export interface Camera {
  readonly x: number;
  readonly y: number;
  readonly zoom: number;
}

/** A saved JSON value, or null when absent or unreadable. */
export function parseJson(text: string | null | undefined): unknown {
  if (!text) return null;
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;

/** A saved camera, or null when the saved value is not one. */
export function asCamera(v: unknown): Camera | null {
  if (!isRecord(v)) return null;
  const { x, y, zoom } = v;
  return typeof x === "number" && typeof y === "number" && typeof zoom === "number" ? { x, y, zoom } : null;
}

/** A saved selection, or null when the saved value is not one. */
export function asSelection(v: unknown): Selection {
  if (!isRecord(v)) return null;
  const { kind, id } = v;
  if (kind === "box" && typeof id === "string") return { kind, id };
  if (kind === "exchange" && typeof id === "number") return { kind, id };
  return null;
}
