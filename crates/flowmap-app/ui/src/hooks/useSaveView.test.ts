// @vitest-environment jsdom
import { renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { box, view } from "../model/test-data";
import { useSaveView } from "./useSaveView";

const saveView = vi.fn((_v: unknown) => Promise.resolve(null));
vi.mock("../backend", () => ({ backend: { saveView: (v: unknown): Promise<null> => saveView(v) } }));
const viewport = { getViewport: (): { x: number; y: number; zoom: number } => ({ x: 0, y: 0, zoom: 1 }) };
vi.mock("@xyflow/react", () => ({ useReactFlow: (): typeof viewport => viewport }));

beforeEach(() => {
  vi.useFakeTimers();
  saveView.mockClear();
});
afterEach(() => {
  vi.useRealTimers();
});

describe("useSaveView", () => {
  it("saves nothing while paused, and once after it resumes", () => {
    const v = view({ boxes: [box("a.ts#f")] });
    const hook = renderHook(({ open, paused }) => useSaveView(v, open, null, paused), {
      initialProps: { open: ["."] as readonly string[], paused: true },
    });
    hook.rerender({ open: [".", "src/"], paused: true });
    hook.result.current();
    vi.advanceTimersByTime(1000);
    expect(saveView).not.toHaveBeenCalled();
    hook.rerender({ open: [".", "src/"], paused: false });
    vi.advanceTimersByTime(1000);
    expect(saveView).toHaveBeenCalledOnce();
  });
});
