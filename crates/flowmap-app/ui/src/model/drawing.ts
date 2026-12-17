/** The canvas's draw counter: each draw that takes the canvas bumps it, and only the newest one draws. */
interface Counter {
  current: number;
}

/** A draw taking the canvas: every draw before it gives way. Says whether this one is still the newest. */
export function claim(drawing: Counter): () => boolean {
  const mine = ++drawing.current;
  return () => drawing.current === mine;
}

/** A guard that takes nothing: true until a draw takes the canvas. For a step that must not cancel the draw in flight. */
export function peek(drawing: Counter): () => boolean {
  const seen = drawing.current;
  return () => drawing.current === seen;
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

/** The project and use case on screen. */
interface Screen {
  readonly project: unknown;
  readonly useCase: unknown;
}

/**
 * A redraw that takes nothing: current while `newest` says so, no draw has taken the canvas, and the
 * project and use case on screen are the ones it started on. A use case picked meanwhile wins.
 */
export function sameScreen(drawing: Counter, shown: { readonly current: Screen }, newest: () => boolean): () => boolean {
  const drawn = peek(drawing);
  const { project, useCase } = shown.current;
  return () => newest() && drawn() && shown.current.project === project && shown.current.useCase === useCase;
}
