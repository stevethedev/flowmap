// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { SuggestedUseCase } from "../types";
import { useSuggestions } from "./useSuggestions";

const one = (added: string | null): SuggestedUseCase[] => [
  { id: "save", title: "Save", entry: "a.ts", actor: "Client", site: "a.ts:1", at: "a.ts:1", package: null, added },
];

function deferred(): { promise: Promise<SuggestedUseCase[]>; resolve: (l: SuggestedUseCase[]) => void } {
  let resolve: (l: SuggestedUseCase[]) => void = () => {};
  const promise = new Promise<SuggestedUseCase[]>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

/** Reads that answer in the order the test resolves them. */
function reads(...ds: ReturnType<typeof deferred>[]): () => Promise<SuggestedUseCase[]> {
  const left = ds.map((d) => d.promise);
  return () => left.shift() ?? Promise.reject(new Error("no more reads"));
}

describe("useSuggestions", () => {
  it("keeps the newest read when an older one lands after it", async () => {
    const older = deferred();
    const newer = deferred();
    const read = reads(older, newer);
    const hook = renderHook(() => useSuggestions(read, 1));
    let first: Promise<boolean> = Promise.resolve(false);
    act(() => {
      first = hook.result.current.find(false);
      void hook.result.current.find(false);
    });
    await act(async () => {
      newer.resolve(one("save"));
      await newer.promise;
      older.resolve(one(null));
      await older.promise;
    });
    expect(await first).toBe(false);
    expect(hook.result.current.list).toEqual(one("save"));
  });

  it("a read again after a settings change keeps the old list until the new one lands", async () => {
    const before = deferred();
    const after = deferred();
    const read = reads(before, after);
    const hook = renderHook(() => useSuggestions(read, 1));
    await act(async () => {
      const done = hook.result.current.find(false);
      before.resolve(one(null));
      await done;
    });
    let again: Promise<boolean> = Promise.resolve(false);
    act(() => {
      again = hook.result.current.find(true);
    });
    expect(hook.result.current.list).toEqual(one(null));
    await act(async () => {
      after.resolve(one("save"));
      await again;
    });
    expect(await again).toBe(true);
    expect(hook.result.current.list).toEqual(one("save"));
  });

  it("drops a read from before another folder opened, and forgets the old list", async () => {
    const shown = deferred();
    const slow = deferred();
    const read = reads(shown, slow);
    const hook = renderHook(({ key }) => useSuggestions(read, key), { initialProps: { key: 1 } });
    await act(async () => {
      const done = hook.result.current.find(false);
      shown.resolve(one(null));
      await done;
    });
    let late: Promise<boolean> = Promise.resolve(true);
    act(() => {
      late = hook.result.current.find(true);
    });
    hook.rerender({ key: 2 });
    expect(hook.result.current.list).toBeNull();
    await act(async () => {
      slow.resolve(one("save"));
      await late;
    });
    expect(await late).toBe(false);
    expect(hook.result.current.list).toBeNull();
  });

  it("a failed read rejects only while it is the newest", async () => {
    const failing = (): Promise<SuggestedUseCase[]> => Promise.reject(new Error("no folder is open"));
    const hook = renderHook(() => useSuggestions(failing, 1));
    await act(async () => {
      await expect(hook.result.current.find(false)).rejects.toThrow("no folder is open");
    });
    const stale = deferred();
    let rejectFirst: (e: Error) => void = () => {};
    const first = new Promise<SuggestedUseCase[]>((_, reject) => {
      rejectFirst = reject;
    });
    const queue = [first, stale.promise];
    const next = (): Promise<SuggestedUseCase[]> => queue.shift() ?? failing();
    const two = renderHook(() => useSuggestions(next, 1));
    let older: Promise<boolean> = Promise.resolve(true);
    act(() => {
      older = two.result.current.find(false);
      void two.result.current.find(false);
    });
    await act(async () => {
      rejectFirst(new Error("overtaken"));
      expect(await older).toBe(false);
    });
  });

  it("a read asked for the folder before does nothing to the one open now", async () => {
    const shown = deferred();
    const read = reads(shown);
    const hook = renderHook(({ key }) => useSuggestions(read, key), { initialProps: { key: 1 } });
    const before = hook.result.current.find;
    hook.rerender({ key: 2 });
    let now: Promise<boolean> = Promise.resolve(false);
    act(() => {
      now = hook.result.current.find(false);
    });
    let stale: Promise<boolean> = Promise.resolve(true);
    act(() => {
      stale = before(false);
    });
    expect(await stale).toBe(false);
    await act(async () => {
      shown.resolve(one("save"));
      await now;
    });
    expect(await now).toBe(true);
    expect(hook.result.current.list).toEqual(one("save"));
  });
});
