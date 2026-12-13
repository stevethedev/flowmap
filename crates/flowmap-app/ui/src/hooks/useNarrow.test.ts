// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NARROW, useNarrow } from "./useNarrow";

afterEach(() => {
  vi.unstubAllGlobals();
});

/** A stand-in for matchMedia whose answer the test changes, telling the listeners. */
function fakeMedia(matches: boolean): { set: (m: boolean) => void; asked: string[] } {
  const listeners = new Set<() => void>();
  const asked: string[] = [];
  const media = {
    matches,
    addEventListener: (_: string, f: () => void): void => {
      listeners.add(f);
    },
    removeEventListener: (_: string, f: () => void): void => {
      listeners.delete(f);
    },
  };
  vi.stubGlobal("matchMedia", (q: string): typeof media => {
    asked.push(q);
    return media;
  });
  return {
    asked,
    set: (m): void => {
      media.matches = m;
      for (const f of listeners) f();
    },
  };
}

describe("useNarrow", () => {
  it("follows the window across the narrow width", () => {
    const media = fakeMedia(false);
    const { result } = renderHook(() => useNarrow());
    expect(result.current).toBe(false);
    act(() => {
      media.set(true);
    });
    expect(result.current).toBe(true);
    expect(new Set(media.asked)).toEqual(new Set([NARROW]));
  });

  it("starts narrow in a narrow window, and is wide where matchMedia is missing", () => {
    fakeMedia(true);
    expect(renderHook(() => useNarrow()).result.current).toBe(true);
    vi.stubGlobal("matchMedia", undefined);
    expect(renderHook(() => useNarrow()).result.current).toBe(false);
  });
});
