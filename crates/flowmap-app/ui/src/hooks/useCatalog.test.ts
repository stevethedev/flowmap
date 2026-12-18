// @vitest-environment jsdom
import { act, renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { CatalogList } from "../types";
import { useCatalog } from "./useCatalog";

const list: CatalogList = { entries: [], complete: true };

function deferred(): { promise: Promise<CatalogList>; resolve: (l: CatalogList) => void } {
  let resolve: (l: CatalogList) => void = () => {};
  const promise = new Promise<CatalogList>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

describe("useCatalog", () => {
  it("reads the catalog, and says when it could not", async () => {
    let next: () => Promise<CatalogList> = () => Promise.resolve(list);
    const hook = renderHook(() => useCatalog(() => next(), 1));
    expect(hook.result.current.list).toBeUndefined();
    act(() => {
      hook.result.current.refresh();
    });
    await waitFor(() => {
      expect(hook.result.current.list).toEqual(list);
    });
    next = (): Promise<CatalogList> => Promise.reject(new Error("no folder is open"));
    act(() => {
      hook.result.current.refresh();
    });
    await waitFor(() => {
      expect(hook.result.current.list).toBeNull();
    });
  });

  it("drops a read that lands after another project opened, and forgets the old list", async () => {
    const slow = deferred();
    const hook = renderHook(({ key }) => useCatalog(() => slow.promise, key), { initialProps: { key: 1 } });
    act(() => {
      hook.result.current.refresh();
    });
    hook.rerender({ key: 2 });
    await act(async () => {
      slow.resolve(list);
      await slow.promise;
    });
    expect(hook.result.current.list).toBeUndefined();
  });

  it("keeps the newest read when an older one lands after it", async () => {
    const older = deferred();
    const newer = deferred();
    const reads = [older.promise, newer.promise];
    const hook = renderHook(() => useCatalog(() => reads.shift() ?? Promise.reject(new Error("no more")), 1));
    act(() => {
      hook.result.current.refresh();
      hook.result.current.refresh();
    });
    const fresh: CatalogList = { entries: [], complete: false };
    await act(async () => {
      newer.resolve(fresh);
      await newer.promise;
      older.resolve(list);
      await older.promise;
    });
    expect(hook.result.current.list).toEqual(fresh);
  });
});
