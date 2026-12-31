// What every part of the view reads from the analysis on screen, without passing it down.
import { createContext, useContext } from "react";
import type { Changes } from "./layout";
import type { BoxFacts } from "./model/boxes";
import type { Mark, Trace } from "./model/selection";
import type { Since } from "./model/since";

export interface Ui extends BoxFacts {
  readonly trace: Trace | null;
  /** Whether a datum can be traced: not in the system view, where each use case names its own. */
  readonly canTrace: boolean;
  readonly mark: (datum: string) => Mark;
  readonly pickDatum: (d: string) => void;
  readonly toggle: (id: string, opening: boolean) => void;
  /** Where a numbered datum was made (Rule 2.7). */
  readonly madeAt: (datum: string) => string | null;
  /** What the last save changed, for a few seconds. */
  readonly changed: Changes | null;
  /** Names the traced datum on every line; "" gives back the code's name. An error, or null. */
  readonly rename: (datum: string, name: string) => Promise<string | null>;
  /** The selected box, which a search can choose as well as a click. */
  readonly selectedBox: string | null;
  /** Boxes Shift- or Cmd-clicked for a group (design: Groups). */
  readonly pickedBoxes: ReadonlySet<string>;
  /** The selected exchange, whose row on its line's card is marked. */
  readonly selectedExchange: number | null;
  /** Against an earlier commit: how a box or an exchange differs, if it does. */
  readonly since: Since | null;
  /** The boxes open now, for finding a line's calls in the code. */
  readonly open: readonly string[];
  /** How many calls Flowmap cannot see into each box on screen makes (design: Teaching Flowmap). */
  readonly unknownOf: ReadonlyMap<string, number>;
}

export const UiContext = createContext<Ui | null>(null);

export function useUi(): Ui {
  const ui = useContext(UiContext);
  if (!ui) throw new Error("useUi outside UiContext.Provider");
  return ui;
}
