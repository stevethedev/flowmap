/** The canvas's draw counter: each draw that takes the canvas bumps it, and only the newest one draws. */
interface Counter {
  current: number;
}

/** A draw taking the canvas: every draw before it gives way. Says whether this one is still the newest. */
export function claim(drawing: Counter): () => boolean {
  const mine = ++drawing.current;
  return () => drawing.current === mine;
}

/**
 * A redraw of the system view: while it is on screen, it takes the canvas like any draw; otherwise it
 * starts nothing (`null`) and takes nothing.
 */
export function claimSystem(drawing: Counter, onSystem: () => boolean): (() => boolean) | null {
  if (!onSystem()) return null;
  const current = claim(drawing);
  return () => onSystem() && current();
}
