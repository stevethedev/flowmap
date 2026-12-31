// For component tests: a Ui with every field filled, then overrides, and a render inside it.
import { render, type RenderResult } from "@testing-library/react";
import type { ReactNode } from "react";
import { vi } from "vitest";
import { markOf } from "../model/selection";
import { UiContext, type Ui } from "../ui";

export function fakeUi(over: Partial<Ui> = {}): Ui {
  const trace = over.trace ?? null;
  return {
    notesOf: new Map(),
    gapsOf: new Map(),
    linesOf: new Map(),
    unknownOf: new Map(),
    trace,
    canTrace: true,
    mark: (d) => markOf(trace, d),
    pickDatum: vi.fn<Ui["pickDatum"]>(),
    toggle: vi.fn<Ui["toggle"]>(),
    madeAt: () => null,
    changed: null,
    rename: vi.fn<Ui["rename"]>(() => Promise.resolve(null)),
    selectedBox: null,
    pickedBoxes: new Set(),
    selectedExchange: null,
    since: null,
    open: [],
    ...over,
  };
}

export function renderInUi(node: ReactNode, ui: Ui = fakeUi()): RenderResult {
  return render(<UiContext.Provider value={ui}>{node}</UiContext.Provider>);
}
