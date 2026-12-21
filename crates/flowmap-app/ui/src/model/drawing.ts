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

/**
 * The screen as `sameScreen` should compare it: the project by how many projects have opened, since a rename
 * replaces the project object of the same open and must not stop a redraw on its way.
 */
export function openedScreen(opens: Counter, shown: { readonly current: Screen }): { readonly current: Screen } {
  return {
    get current(): Screen {
      return { project: opens.current, useCase: shown.current.useCase };
    },
  };
}

/** What holds the saving of the view on screen: each is a diagram that is not the use case's own, or one still on its way. */
export interface SaveHolds {
  /** A suggestion tried before it is added is on the canvas. */
  readonly tried: boolean;
  /** A catalog entry's preview is on the canvas. */
  readonly previewing: boolean;
  /** A use case is analyzed. */
  readonly busy: boolean;
  /** A saved file's redraw is on its way. */
  readonly redrawing: boolean;
  /** The system view is made again. */
  readonly redrawingSystem: boolean;
  /** A dropped try's or preview's diagram is still on screen, until the use case's own is drawn. */
  readonly leftover: boolean;
}

/** Whether saving the view waits: the use case's own diagram is saved, never a try's or a preview's. */
export function savePaused(holds: SaveHolds): boolean {
  return holds.tried || holds.previewing || holds.busy || holds.redrawing || holds.redrawingSystem || holds.leftover;
}
