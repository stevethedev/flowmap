import { useCallback, useEffect, useRef, useState } from "react";
import { sinceOf, type Since } from "../model/since";
import type { CatalogRow, Key, Preview, UnknownCall, View } from "../types";

/** What teaching needs from the backend. */
export interface TeachApi {
  readonly unknownCalls: () => Promise<UnknownCall[]>;
  readonly previewEntry: (toml: string, site: string, origin: Key, open: readonly string[]) => Promise<Preview>;
  /** Whether the re-run it starts stored a fresh analysis, whose update redraws the diagram. */
  readonly saveEntry: (toml: string, site: string) => Promise<boolean>;
  /** As `saveEntry`, for an entry put in place of one the project has, if it still reads as `expect` (its row's text). */
  readonly replaceEntry: (kind: string, index: number, expect: string, toml: string, site: string) => Promise<boolean>;
}

export interface Teaching {
  /** The use case's calls Flowmap cannot see into, once read. */
  readonly unknown: readonly UnknownCall[] | null;
  /** The call being taught, if one is. */
  readonly teaching: UnknownCall | null;
  /** The catalog entry being edited, when Teach was opened from the catalog rather than a call. */
  readonly editing: CatalogRow | null;
  readonly start: (call: UnknownCall, editing?: CatalogRow) => void;
  readonly stop: () => Promise<void>;
  /** Lets go of the call and its preview without redrawing: the diagram under it is going away. */
  readonly reset: () => void;
  /** Whether the canvas shows a preview rather than the analysis. */
  readonly previewing: boolean;
  /** Whether Back is putting the diagram back: until it is drawn, the preview's boxes are still on screen. */
  readonly restoring: boolean;
  /** The preview's marks against the diagram without the entry. */
  readonly since: Since | null;
  /** The preview, why there is none, or null when it was let go before it landed. */
  readonly preview: (toml: string) => Promise<Preview | string | null>;
  /**
   * Puts the diagram back; with `current`, only while it still holds (a run that overtook it is not drawn over). With nothing
   * to put back, waits for a Back still drawing it.
   */
  readonly back: (current?: () => boolean) => Promise<void>;
  /** Lets the preview go without redrawing: a re-analysis has put the diagram back already, or another project replaces it. */
  readonly drop: () => void;
  /** Saved, and whether this call is still the one taught; or why it was not saved. */
  readonly save: (toml: string) => Promise<Saved | string>;
}

/** A save that went through; `current` is false when teaching stopped or moved to another call before it did. */
export interface Saved {
  readonly current: boolean;
}

/**
 * The same call read again: same line, callee, arguments and keys, so an argument index still means the same thing
 * and the draft's key is still one of the call's.
 */
const sameCall = (a: UnknownCall, b: UnknownCall): boolean =>
  a.site === b.site &&
  a.callee === b.callee &&
  a.args.length === b.args.length &&
  a.args.every((x, i) => x === b.args[i]) &&
  a.keys.length === b.keys.length &&
  a.keys.every((k, i) => k.module === b.keys[i]?.module && k.function === b.keys[i]?.function);

/** What the preview is marked against, in the words a line's tooltip uses. */
const WITHOUT = { short: "without the entry", title: "The diagram before this entry" };

/**
 * Teaching Flowmap a call (design: Teaching Flowmap): the preview takes the canvas, marked
 * as Compare marks a commit, and Back puts the diagram back. A save re-runs the analysis,
 * whose update redraws, so the preview is simply let go; when that run drew nothing, the
 * diagram is put back here. Leaving the Teach panel stops teaching and puts it back too.
 */
export function useTeaching(
  api: TeachApi,
  {
    view,
    open,
    show,
    enabled,
    scope,
    visible,
  }: {
    view: View | null;
    open: readonly string[];
    /** Draws a view; with `current`, only when it still says yes once laid out. */
    show: (v: View, o: readonly string[], current?: () => boolean) => Promise<void>;
    enabled: boolean;
    /** The use case on screen: another one lets go of the call and its preview. */
    scope: string;
    /** Whether the Teach panel is on screen: without it there is no Save or Back, so teaching stops. */
    visible: boolean;
  },
): Teaching {
  const [unknown, setUnknown] = useState<readonly UnknownCall[] | null>(null);
  const [teaching, setTeaching] = useState<UnknownCall | null>(null);
  const [editing, setEditing] = useState<CatalogRow | null>(null);
  const [shown, setShown] = useState<{ since: Since; before: { view: View; open: readonly string[] } } | null>(null);
  const previewing = shown !== null;
  const latest = useRef({ view, open, shown, teaching, editing });
  latest.current = { view, open, shown, teaching, editing };
  // Bumped whenever what a pending preview was asked for is let go: one that lands after shows nothing.
  const request = useRef(0);
  // A preview being drawn, and the diagram it covers: Back pressed meanwhile puts that back once it is drawn.
  // Whatever else lets it go (an update, another use case) has drawn the diagram already.
  const drawing = useRef<{ drawn: Promise<void>; before: { view: View; open: readonly string[] } } | null>(null);
  // Bumped whenever the call taught is stopped or replaced by another: a save that lands after leaves it alone.
  // An update that takes the call away does not bump it, since a save's own re-analysis does that.
  const session = useRef(0);
  // The diagram Back is putting back: a Back meanwhile finds nothing shown, and waits for this one instead.
  const restoring = useRef<Promise<void> | null>(null);
  const [restoringShown, setRestoringShown] = useState(false);

  const letGo = useCallback((): void => {
    request.current += 1;
    drawing.current = null;
    setTeaching(null);
    setEditing(null);
    setShown(null);
  }, []);
  const forget = useCallback((): void => {
    session.current += 1;
    letGo();
  }, [letGo]);

  useEffect(forget, [scope, forget]);

  // The analysis went away (another project): the call and its preview go with it.
  const analyzed = view !== null;
  useEffect(() => {
    if (!analyzed) forget();
  }, [analyzed, forget]);

  useEffect(() => {
    if (!enabled || !view) {
      setUnknown(null);
      return;
    }
    if (latest.current.shown) return;
    let live = true;
    api.unknownCalls().then(
      (u) => {
        if (!live) return;
        setUnknown(u);
        // An entry being edited stands for its own call, never one this list holds: it stays, and Save's
        // check against the file catches an entry that changed meanwhile.
        if (latest.current.editing) return;
        // The call taught, as this analysis has it: its reach is counted again, and a call whose
        // arguments moved or that went away is let go, since a draft's argument index would point elsewhere.
        const t = latest.current.teaching;
        if (!t) return;
        const fresh = u.find((c) => sameCall(c, t));
        if (fresh) setTeaching(fresh);
        else letGo();
      },
      () => {
        if (live) setUnknown(null);
      },
    );
    return (): void => {
      live = false;
    };
  }, [api, view, enabled, letGo]);

  const back = useCallback(
    async (current?: () => boolean): Promise<void> => {
      // A preview still pending is let go too: it would show what Back took away.
      request.current += 1;
      const s = latest.current.shown;
      const d = drawing.current;
      let redraw: Promise<void> | null = null;
      if (s) {
        // Now, not at the next render: a Back in the same tick waits for this redraw rather than drawing again.
        latest.current = { ...latest.current, shown: null };
        setShown(null);
        redraw = show(s.before.view, s.before.open, current);
      } else if (d) {
        drawing.current = null;
        redraw = (async (): Promise<void> => {
          try {
            await d.drawn;
          } finally {
            await show(d.before.view, d.before.open, current);
          }
        })();
      }
      if (!redraw) {
        await restoring.current;
        return;
      }
      restoring.current = redraw;
      setRestoringShown(true);
      try {
        await redraw;
      } finally {
        if (restoring.current === redraw) {
          restoring.current = null;
          setRestoringShown(false);
        }
      }
    },
    [show],
  );

  const preview = useCallback(
    async (toml: string): Promise<Preview | string | null> => {
      if (!teaching) return "Pick a call to teach first.";
      const origin = teaching.keys.at(0);
      if (!origin) return "This call has no name Flowmap can look up.";
      const { view: v, open: o, shown: s } = latest.current;
      const before = s?.before ?? (v ? { view: v, open: o } : null);
      if (!before) return "Nothing is analyzed.";
      request.current += 1;
      const asked = request.current;
      try {
        const p = await api.previewEntry(toml, teaching.site, origin, before.open);
        if (asked !== request.current) return null;
        const mine = { drawn: show(p.view, before.open, () => asked === request.current), before };
        drawing.current = mine;
        try {
          await mine.drawn;
        } finally {
          if (drawing.current === mine) drawing.current = null;
        }
        if (asked !== request.current) return null;
        setShown({ since: sinceOf(WITHOUT, p.comparison), before });
        return p;
      } catch (e) {
        return asked === request.current ? String(e) : null;
      }
    },
    [api, show, teaching],
  );

  const save = useCallback(
    async (toml: string): Promise<Saved | string> => {
      if (!teaching) return "Pick a call to teach first.";
      const mine = session.current;
      try {
        const redrawn = editing
          ? await api.replaceEntry(editing.kind, editing.index, editing.text, toml, teaching.site)
          : await api.saveEntry(toml, teaching.site);
        if (mine !== session.current) return { current: false };
        const s = latest.current.shown;
        forget();
        if (!redrawn && s) await show(s.before.view, s.before.open);
        return { current: true };
      } catch (e) {
        return String(e);
      }
    },
    [api, teaching, editing, forget, show],
  );

  const drop = useCallback((): void => {
    request.current += 1;
    drawing.current = null;
    // Now, not at the next render: a Back in the same tick (another project opening) finds nothing to put back.
    latest.current = { ...latest.current, shown: null };
    setShown(null);
  }, []);

  const start = useCallback((call: UnknownCall, row?: CatalogRow): void => {
    request.current += 1;
    session.current += 1;
    setTeaching(call);
    setEditing(row ?? null);
  }, []);
  const stop = useCallback(async (): Promise<void> => {
    request.current += 1;
    session.current += 1;
    setTeaching(null);
    setEditing(null);
    await back();
  }, [back]);

  // The panel went away (another panel, or the side panel hidden): its draft and its Back go too.
  const taught = teaching !== null;
  useEffect(() => {
    if (!visible && taught) void stop();
  }, [visible, taught, stop]);

  return {
    unknown,
    teaching,
    editing,
    start,
    stop,
    reset: forget,
    previewing,
    restoring: restoringShown,
    since: shown?.since ?? null,
    preview,
    back,
    drop,
    save,
  };
}
