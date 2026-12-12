// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HOVER_MS } from "../model/motion";
import { box, exchange, view } from "../model/test-data";
import { useHoverFocus } from "./useHoverFocus";

const v = view({ boxes: [box("a"), box("b"), box("c")], exchanges: [exchange(1, "a", "b")] });

describe("hover focus over time", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("focuses a box only once the pointer has rested on it", () => {
    const { result } = renderHook(() => useHoverFocus(v));
    act(() => {
      result.current.enter("a");
      vi.advanceTimersByTime(HOVER_MS - 1);
    });
    expect(result.current.focus).toBeNull();
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect([...(result.current.focus?.boxes ?? [])].sort()).toEqual(["a", "b"]);
  });

  it("passes over a box crossed on the way", () => {
    const { result } = renderHook(() => useHoverFocus(v));
    act(() => {
      result.current.enter("a");
      vi.advanceTimersByTime(50);
      result.current.leave();
      result.current.enter("c");
      vi.advanceTimersByTime(HOVER_MS);
    });
    expect([...(result.current.focus?.boxes ?? [])]).toEqual(["c"]);
  });

  it("lets go once the pointer has left", () => {
    const { result } = renderHook(() => useHoverFocus(v));
    act(() => {
      result.current.enter("a");
      vi.advanceTimersByTime(HOVER_MS);
      result.current.leave();
      vi.advanceTimersByTime(HOVER_MS);
    });
    expect(result.current.focus).toBeNull();
  });
});
