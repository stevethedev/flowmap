// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Ranked } from "../types";
import { useRanking, type RankApi } from "./useRanking";

const ranked = (id: string, done: number): Ranked => ({
  id,
  rank: { actors: ["Client"], queues: 0, lines: 4 },
  error: null,
  done,
  total: 2,
});

describe("useRanking", () => {
  it("ranks once the suggestions are found, counts as each comes in, and stops when the panel closes", () => {
    let send: (r: Ranked) => void = () => {};
    const api: RankApi = {
      rankSuggestions: vi.fn((on: (r: Ranked) => void) => {
        send = on;
        return new Promise<null>(() => {});
      }),
      stopRanking: vi.fn(() => Promise.resolve(null)),
    };
    const hook = renderHook(({ found, active }) => useRanking(api, found, active), {
      initialProps: { found: null as readonly unknown[] | null, active: true },
    });
    expect(api.rankSuggestions).not.toHaveBeenCalled();
    const found = [1, 2];
    hook.rerender({ found, active: true });
    expect(api.rankSuggestions).toHaveBeenCalledOnce();
    act(() => {
      send(ranked("a", 1));
    });
    expect(hook.result.current.progress).toEqual({ done: 1, total: 2 });
    expect(hook.result.current.ranks.get("a")?.lines).toBe(4);
    hook.rerender({ found, active: false });
    expect(api.stopRanking).toHaveBeenCalled();
  });

  it("keeps no rank for a suggestion that did not run", () => {
    let send: (r: Ranked) => void = () => {};
    const api: RankApi = {
      rankSuggestions: vi.fn((on: (r: Ranked) => void) => {
        send = on;
        return Promise.resolve(null);
      }),
      stopRanking: vi.fn(() => Promise.resolve(null)),
    };
    const found = [1];
    const hook = renderHook(() => useRanking(api, found, true));
    act(() => {
      send({ id: "b", rank: null, error: "no such function", done: 1, total: 1 });
    });
    expect(hook.result.current.ranks.has("b")).toBe(false);
    expect(hook.result.current.progress).toEqual({ done: 1, total: 1 });
  });

  it("never counts backwards when results arrive out of order", () => {
    let send: (r: Ranked) => void = () => {};
    const api: RankApi = {
      rankSuggestions: vi.fn((on: (r: Ranked) => void) => {
        send = on;
        return new Promise<null>(() => {});
      }),
      stopRanking: vi.fn(() => Promise.resolve(null)),
    };
    const found = [1, 2, 3];
    const hook = renderHook(() => useRanking(api, found, true));
    act(() => {
      send({ ...ranked("a", 3), total: 3 });
      send({ ...ranked("b", 2), total: 3 });
    });
    expect(hook.result.current.progress).toEqual({ done: 3, total: 3 });
  });

  it("starts a new ranking only after the last stop reached the backend", async () => {
    // The backend stops whatever ranking is current: a stop handled after the new start would stop it.
    const order: string[] = [];
    let release: (v: null) => void = () => {};
    const api: RankApi = {
      rankSuggestions: vi.fn(() => {
        order.push("rank");
        return new Promise<null>(() => {});
      }),
      stopRanking: vi.fn(() => {
        order.push("stop");
        return new Promise<null>((r) => (release = r));
      }),
    };
    const hook = renderHook(({ found }) => useRanking(api, found, true), { initialProps: { found: [1] as readonly unknown[] } });
    expect(order).toEqual(["rank"]);
    hook.rerender({ found: [1, 2] });
    await act(async () => {
      await Promise.resolve();
    });
    expect(order).toEqual(["rank", "stop"]);
    await act(async () => {
      release(null);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(order).toEqual(["rank", "stop", "rank"]);
  });

  it("starts nothing when the panel closed while the last stop was on its way", async () => {
    let release: (v: null) => void = () => {};
    const api: RankApi = {
      rankSuggestions: vi.fn(() => new Promise<null>(() => {})),
      stopRanking: vi.fn(() => new Promise<null>((r) => (release = r))),
    };
    const hook = renderHook(({ found, active }) => useRanking(api, found, active), {
      initialProps: { found: [1] as readonly unknown[], active: true },
    });
    hook.rerender({ found: [1, 2], active: true });
    hook.rerender({ found: [1, 2], active: false });
    await act(async () => {
      release(null);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(api.rankSuggestions).toHaveBeenCalledOnce();
  });
});
