// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UpdateOffer } from "../types";
import { CHECK_EVERY_MS, checkReport, FIRST_CHECK_MS, useAppUpdate, type UpdateApi } from "./useAppUpdate";

const offer: UpdateOffer = { version: "0.2.0", current: "0.1.0", notes: "### Minor Changes\n\n- A thing." };

/** A promise and the means to settle it, for answers that arrive when the test says. */
function later<T>(): { promise: Promise<T>; resolve: (v: T) => void; reject: (e: unknown) => void } {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function api(over: Partial<UpdateApi> = {}): UpdateApi {
  return { check: vi.fn(() => Promise.resolve(null)), install: vi.fn(() => new Promise(() => {})), ...over };
}

describe("in-app updates", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("checks by itself soon after launch, then every few hours", async () => {
    const a = api();
    renderHook(() => useAppUpdate(a, true));
    await act(() => vi.advanceTimersByTimeAsync(FIRST_CHECK_MS - 1));
    expect(a.check).not.toHaveBeenCalled();
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(a.check).toHaveBeenCalledTimes(1);
    await act(() => vi.advanceTimersByTimeAsync(CHECK_EVERY_MS));
    expect(a.check).toHaveBeenCalledTimes(2);
  });

  it("does not check by itself when that is turned off, but does when asked", async () => {
    const a = api({ check: vi.fn(() => Promise.resolve(offer)) });
    const { result } = renderHook(() => useAppUpdate(a, false));
    await act(() => vi.advanceTimersByTimeAsync(CHECK_EVERY_MS));
    expect(a.check).not.toHaveBeenCalled();
    await act(async () => {
      result.current.check();
      await Promise.resolve();
    });
    expect(result.current.state).toEqual({ status: "available", update: offer });
  });

  it("says this is the newest version when a check finds nothing newer", async () => {
    const { result } = renderHook(() => useAppUpdate(api(), false));
    await act(async () => {
      result.current.check();
      await Promise.resolve();
    });
    expect(result.current.state).toEqual({ status: "current" });
  });

  it("keeps quiet when a check it made by itself fails, since the network may be down", async () => {
    const a = api({ check: vi.fn(() => Promise.reject(new Error("offline"))) });
    const { result } = renderHook(() => useAppUpdate(a, true));
    await act(() => vi.advanceTimersByTimeAsync(FIRST_CHECK_MS));
    expect(result.current.state).toEqual({ status: "idle" });
  });

  it("reports a failed check someone asked for, also when it joined one on its way", async () => {
    const answer = later<UpdateOffer | null>();
    const a = api({ check: vi.fn(() => answer.promise) });
    const { result } = renderHook(() => useAppUpdate(a, true));
    await act(() => vi.advanceTimersByTimeAsync(FIRST_CHECK_MS));
    await act(async () => {
      result.current.check();
      answer.reject(new Error("offline"));
      await answer.promise.catch(() => {});
    });
    expect(a.check).toHaveBeenCalledTimes(1);
    expect(result.current.state).toEqual({ status: "failed", message: "Couldn't check for updates: offline" });
  });

  it("installs what is on offer, showing the download's progress", async () => {
    let report: (p: number | null) => void = () => {};
    const a = api({
      check: vi.fn(() => Promise.resolve(offer)),
      install: vi.fn((_version: string, onProgress: (p: number | null) => void) => {
        report = onProgress;
        return new Promise(() => {});
      }),
    });
    const { result } = renderHook(() => useAppUpdate(a, false));
    await act(async () => {
      result.current.check();
      await Promise.resolve();
    });
    act(() => {
      result.current.install();
    });
    expect(result.current.state).toEqual({ status: "installing", update: offer, percent: 0 });
    // The version on offer goes with it, so Rust installs that one or none.
    expect(a.install).toHaveBeenCalledWith("0.2.0", expect.any(Function));
    act(() => {
      report(40);
    });
    expect(result.current.state).toEqual({ status: "installing", update: offer, percent: 40 });
    act(() => {
      report(null);
    });
    expect(result.current.state).toEqual({ status: "installing", update: offer, percent: null });
  });

  it("offers to try again when the install fails, and a check meanwhile does not hide it", async () => {
    const installed = later<unknown>();
    const a = api({ check: vi.fn(() => Promise.resolve(offer)), install: vi.fn(() => installed.promise) });
    const { result } = renderHook(() => useAppUpdate(a, false));
    await act(async () => {
      result.current.check();
      await Promise.resolve();
    });
    act(() => {
      result.current.install();
      result.current.check(); // dropped while installing
    });
    await act(async () => {
      installed.reject(new Error("signature does not match"));
      await installed.promise.catch(() => {});
    });
    expect(a.check).toHaveBeenCalledTimes(1);
    expect(result.current.state).toEqual({
      status: "failed",
      message: "The update didn't install: signature does not match",
      update: offer,
    });
    act(() => {
      result.current.install();
    });
    expect(a.install).toHaveBeenCalledTimes(2);
  });

  it("keeps a failed install's error when a check begun before the install answers after it", async () => {
    const later1 = later<UpdateOffer | null>();
    const answers = [Promise.resolve(offer), later1.promise];
    const installed = later<unknown>();
    const a = api({ check: vi.fn(() => answers.shift() ?? Promise.resolve(null)), install: vi.fn(() => installed.promise) });
    const { result } = renderHook(() => useAppUpdate(a, true));
    await act(() => vi.advanceTimersByTimeAsync(FIRST_CHECK_MS));
    expect(result.current.state).toEqual({ status: "available", update: offer });
    await act(() => vi.advanceTimersByTimeAsync(CHECK_EVERY_MS)); // the next check, still waiting for its answer
    expect(a.check).toHaveBeenCalledTimes(2);
    act(() => {
      result.current.install();
    });
    await act(async () => {
      installed.reject(new Error("offline"));
      await installed.promise.catch(() => {});
    });
    await act(async () => {
      later1.resolve(null);
      await later1.promise;
    });
    expect(result.current.state).toEqual({ status: "failed", message: "The update didn't install: offline", update: offer });
  });

  it("does nothing on Install when nothing is on offer", () => {
    const a = api();
    const { result } = renderHook(() => useAppUpdate(a, false));
    act(() => {
      result.current.install();
    });
    expect(a.install).not.toHaveBeenCalled();
  });
});

describe("what a check someone asked for says in the status strip", () => {
  it("says it is checking, and keeps listening", () => {
    expect(checkReport({ status: "checking" }, "0.1.0")).toEqual({ status: { text: "Checking for updates…", tone: "info" }, done: false });
  });

  it("says this is the newest version", () => {
    expect(checkReport({ status: "current" }, "0.1.0")).toEqual({
      status: { text: "Flowmap 0.1.0 is the newest version", tone: "info" },
      done: true,
    });
  });

  it("names the version on offer, so it no longer says it is checking", () => {
    expect(checkReport({ status: "available", update: offer }, "0.1.0")).toEqual({
      status: { text: "Flowmap 0.2.0 is available", tone: "info" },
      done: true,
    });
  });

  it("reports a failed check as an error, and leaves a failed install to the banner", () => {
    expect(checkReport({ status: "failed", message: "Couldn't check for updates: offline" }, "0.1.0")).toEqual({
      status: { text: "Couldn't check for updates: offline", tone: "error" },
      done: true,
    });
    expect(checkReport({ status: "failed", message: "The update didn't install.", update: offer }, "0.1.0")).toBeNull();
  });

  it("says nothing while installing or before any check", () => {
    expect(checkReport({ status: "installing", update: offer, percent: 10 }, "0.1.0")).toBeNull();
    expect(checkReport({ status: "idle" }, "0.1.0")).toBeNull();
  });
});
