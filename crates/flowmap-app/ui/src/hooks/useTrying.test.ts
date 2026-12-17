// @vitest-environment jsdom
import { act, renderHook, type RenderHookResult } from "@testing-library/react";
import { useCallback, useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { Selection } from "../model/selection";
import { box, view } from "../model/test-data";
import type { Shown, Toggle, View } from "../types";
import { useTrying, type Dropped, type TryApi, type Trying } from "./useTrying";

const before = view({ boxes: [box("a.ts#f")] });
const tried = (open: string[]): Shown => ({ view: view({ boxes: [box("src/")] }), open });

/** Lets the promises already settled run on, so the hook reaches its next await. */
async function ticks(): Promise<void> {
  for (let i = 0; i < 5; i += 1) await Promise.resolve();
}

function setup(initial: View | null = before): {
  api: TryApi;
  show: ReturnType<typeof vi.fn>;
  clear: ReturnType<typeof vi.fn>;
  hook: RenderHookResult<Trying & { sel: Selection; setSel: (s: Selection) => void }, unknown>;
} {
  const api: TryApi = {
    trySuggestion: vi.fn((_id: string, open: readonly string[], _toggle: Toggle | null) => Promise.resolve(tried([...open]))),
    stopTrying: vi.fn(() => Promise.resolve(null)),
  };
  const show = vi.fn((_v: View, _o: readonly string[], _isCurrent: () => boolean) => Promise.resolve());
  const clear = vi.fn();
  // As the app does: what is shown becomes the view and the open boxes the hook is given.
  const hook = renderHook(() => {
    const [on, setOn] = useState<{ view: View | null; open: readonly string[] }>({ view: initial, open: ["."] });
    const [sel, setSel] = useState<Selection>(null);
    // As the app's show does: after the layout, nothing is set once the answer is no longer current.
    const shown = useCallback(async (v: View, o: readonly string[], isCurrent: () => boolean): Promise<void> => {
      await show(v, o, isCurrent);
      if (isCurrent()) setOn({ view: v, open: o });
    }, []);
    return { ...useTrying(api, { view: on.view, open: on.open, sel, select: setSel, show: shown, clear }), sel, setSel };
  });
  return { api, show, clear, hook };
}

describe("useTrying", () => {
  it("shows a suggestion's diagram, opens its boxes there, and Back puts the diagram back", async () => {
    const { api, show, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    expect(hook.result.current.tried).toBe("users");
    expect(api.trySuggestion).toHaveBeenLastCalledWith("users", [], null);
    await act(async () => {
      await hook.result.current.toggle("src/", true);
    });
    // Rust opens or closes the box in the try's own tree.
    expect(api.trySuggestion).toHaveBeenLastCalledWith("users", [], { id: "src/", opening: true });
    await act(async () => {
      await hook.result.current.back();
    });
    expect(api.stopTrying).toHaveBeenCalled();
    expect(show).toHaveBeenLastCalledWith(before, ["."], expect.any(Function));
    expect(hook.result.current.tried).toBeNull();
  });

  it("keeps the diagram from before the first try when another suggestion is tried", async () => {
    const { show, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    await act(async () => {
      await hook.result.current.start("orders");
    });
    await act(async () => {
      await hook.result.current.back();
    });
    expect(show).toHaveBeenLastCalledWith(before, ["."], expect.any(Function));
  });

  it("gives back why a suggestion could not be tried", async () => {
    const { api, hook } = setup();
    vi.mocked(api.trySuggestion).mockRejectedValueOnce("entry not found");
    let got: string | null = null;
    await act(async () => {
      got = await hook.result.current.start("bad");
    });
    expect(got).toBe("entry not found");
    expect(hook.result.current.tried).toBeNull();
  });

  it("shows nothing from a try that resolves after Back", async () => {
    const { api, show, hook } = setup();
    let resolve: (s: Shown) => void = () => {};
    vi.mocked(api.trySuggestion).mockReturnValueOnce(new Promise<Shown>((r) => (resolve = r)));
    let pending: Promise<string | null> = Promise.resolve(null);
    act(() => {
      pending = hook.result.current.start("users");
    });
    await act(async () => {
      await hook.result.current.back();
    });
    await act(async () => {
      resolve(tried([]));
      await pending;
    });
    expect(show).not.toHaveBeenCalled();
    expect(hook.result.current.tried).toBeNull();
  });

  it("ignores an older try that resolves after a newer one", async () => {
    const { api, show, hook } = setup();
    let resolve: (s: Shown) => void = () => {};
    vi.mocked(api.trySuggestion).mockReturnValueOnce(new Promise<Shown>((r) => (resolve = r)));
    let older: Promise<string | null> = Promise.resolve(null);
    act(() => {
      older = hook.result.current.start("users");
    });
    await act(async () => {
      await hook.result.current.start("orders");
    });
    await act(async () => {
      resolve(tried(["stale/"]));
      await older;
    });
    expect(show).toHaveBeenCalledOnce();
    expect(hook.result.current.tried).toBe("orders");
  });

  it("clears the canvas on Back when nothing was shown before", async () => {
    const { show, clear, hook } = setup(null);
    await act(async () => {
      await hook.result.current.start("users");
    });
    await act(async () => {
      await hook.result.current.back();
    });
    expect(clear).toHaveBeenCalledOnce();
    expect(show).toHaveBeenCalledOnce();
  });

  it("lets the backend's copy go when the try is dropped", async () => {
    const { api, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    act(() => {
      hook.result.current.drop();
    });
    expect(api.stopTrying).toHaveBeenCalled();
    expect(hook.result.current.tried).toBeNull();
  });

  it("stays tried until the diagram from before is back, so nothing saves the try", async () => {
    const { api, show, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    let release: (v: null) => void = () => {};
    vi.mocked(api.stopTrying).mockReturnValueOnce(new Promise<null>((r) => (release = r)));
    let pending: Promise<boolean> = Promise.resolve(true);
    act(() => {
      pending = hook.result.current.back();
    });
    expect(hook.result.current.tried).toBe("users");
    await act(async () => {
      release(null);
      await pending;
    });
    expect(show).toHaveBeenLastCalledWith(before, ["."], expect.any(Function));
    expect(hook.result.current.tried).toBeNull();
  });

  it("puts the diagram back even when the backend fails to let the try go", async () => {
    const { api, show, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    vi.mocked(api.stopTrying).mockRejectedValueOnce("gone");
    await act(async () => {
      await hook.result.current.back();
    });
    expect(show).toHaveBeenLastCalledWith(before, ["."], expect.any(Function));
    expect(hook.result.current.tried).toBeNull();
  });

  it("lets the backend's copy go when a toggle answers after Back", async () => {
    const { api, show, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    let resolve: (s: Shown) => void = () => {};
    vi.mocked(api.trySuggestion).mockReturnValueOnce(new Promise<Shown>((r) => (resolve = r)));
    let pending: Promise<void> = Promise.resolve();
    act(() => {
      pending = hook.result.current.toggle("src/", true);
    });
    await act(async () => {
      await hook.result.current.back();
    });
    vi.mocked(api.stopTrying).mockClear();
    await act(async () => {
      resolve(tried(["src/"]));
      await pending;
    });
    expect(api.stopTrying).toHaveBeenCalledOnce();
    expect(show).toHaveBeenLastCalledWith(before, ["."], expect.any(Function));
  });

  it("keeps the diagram from before for a try started while Back is on its way", async () => {
    const { api, show, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    let release: (v: null) => void = () => {};
    vi.mocked(api.stopTrying).mockReturnValueOnce(new Promise<null>((r) => (release = r)));
    let pending: Promise<boolean> = Promise.resolve(true);
    let started: Promise<string | null> = Promise.resolve(null);
    act(() => {
      pending = hook.result.current.back();
      started = hook.result.current.start("orders");
    });
    // The try waits for Back's let-go to reach the backend, then takes the canvas.
    await act(async () => {
      release(null);
      await pending;
      await started;
    });
    expect(hook.result.current.tried).toBe("orders");
    await act(async () => {
      await hook.result.current.back();
    });
    expect(show).toHaveBeenLastCalledWith(before, ["."], expect.any(Function));
  });

  it("opens no box in a try while Back is on its way", async () => {
    const { api, show, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    let release: (v: null) => void = () => {};
    vi.mocked(api.stopTrying).mockReturnValueOnce(new Promise<null>((r) => (release = r)));
    let pending: Promise<boolean> = Promise.resolve(true);
    act(() => {
      pending = hook.result.current.back();
    });
    vi.mocked(api.trySuggestion).mockClear();
    await act(async () => {
      await hook.result.current.toggle("src/", true);
    });
    await act(async () => {
      release(null);
      await pending;
    });
    expect(api.trySuggestion).not.toHaveBeenCalled();
    expect(show).toHaveBeenLastCalledWith(before, ["."], expect.any(Function));
  });

  it("lets go of the try when the person tried and the drop said so", async () => {
    const { hook } = setup();
    let none: Dropped = { open: [], sel: null };
    act(() => {
      none = hook.result.current.drop();
    });
    expect(none).toBeNull();
    await act(async () => {
      await hook.result.current.start("users");
    });
    let dropped: Dropped = null;
    act(() => {
      dropped = hook.result.current.drop();
    });
    expect(dropped).not.toBeNull();
  });

  it("ends with nothing tried when Back comes while the try is laid out", async () => {
    const { api, show, hook } = setup();
    let laid: () => void = () => {};
    show.mockReturnValueOnce(new Promise<void>((r) => (laid = r)));
    let pending: Promise<string | null> = Promise.resolve(null);
    act(() => {
      pending = hook.result.current.start("users");
    });
    await act(async () => {
      await ticks();
      await hook.result.current.back();
    });
    await act(async () => {
      laid();
      await pending;
    });
    expect(hook.result.current.tried).toBeNull();
    // Nothing tried on screen: the backend's copy goes too.
    expect(api.stopTrying).toHaveBeenCalled();
  });

  it("keeps the diagram from before for a try that starts while Back lays it out", async () => {
    const { show, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    let laid: () => void = () => {};
    show.mockReturnValueOnce(new Promise<void>((r) => (laid = r)));
    let pending: Promise<boolean> = Promise.resolve(true);
    act(() => {
      pending = hook.result.current.back();
    });
    await act(async () => {
      await ticks();
      await hook.result.current.start("orders");
    });
    await act(async () => {
      laid();
      await pending;
    });
    expect(hook.result.current.tried).toBe("orders");
    await act(async () => {
      await hook.result.current.back();
    });
    expect(show).toHaveBeenLastCalledWith(before, ["."], expect.any(Function));
    expect(hook.result.current.tried).toBeNull();
  });

  it("starts a try only once the backend has let the dropped one go", async () => {
    const { api, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    let letGo = (): void => {};
    vi.mocked(api.stopTrying).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          letGo = (): void => {
            resolve(null);
          };
        }),
    );
    vi.mocked(api.trySuggestion).mockClear();
    let started: Promise<string | null> = Promise.resolve(null);
    act(() => {
      hook.result.current.drop();
      started = hook.result.current.start("orders");
    });
    await ticks();
    // A stop that reached the backend after the new try began would let the new try go.
    expect(api.trySuggestion).not.toHaveBeenCalled();
    await act(async () => {
      letGo();
      expect(await started).toBeNull();
    });
    expect(api.trySuggestion).toHaveBeenCalledWith("orders", [], null);
    expect(hook.result.current.tried).toBe("orders");
  });

  it("gives back, when dropped, the boxes open before the try, not the try's own", async () => {
    const { hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    await act(async () => {
      await hook.result.current.toggle("src/", true);
    });
    let kept: Dropped = null;
    act(() => {
      kept = hook.result.current.drop();
    });
    expect(kept).toEqual({ open: ["."], sel: null });
  });

  it("gives back, when dropped, the selection from before the try, not the try's own", async () => {
    const { hook } = setup();
    act(() => {
      hook.result.current.setSel({ kind: "box", id: "a.ts#f" });
    });
    await act(async () => {
      await hook.result.current.start("users");
    });
    act(() => {
      hook.result.current.setSel({ kind: "box", id: "src/" });
    });
    let kept: Dropped = null;
    act(() => {
      kept = hook.result.current.drop();
    });
    expect(kept).toEqual({ open: ["."], sel: { kind: "box", id: "a.ts#f" } });
  });

  it("gives back no boxes when dropped with nothing shown before the try", async () => {
    const { hook } = setup(null);
    await act(async () => {
      await hook.result.current.start("users");
    });
    let kept: Dropped = null;
    act(() => {
      kept = hook.result.current.drop();
    });
    expect(kept).toEqual({ open: [], sel: null });
  });
  it("opens no box in the old try while a newer try is pending", async () => {
    const { api, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    let resolve: (s: Shown) => void = () => {};
    vi.mocked(api.trySuggestion).mockReturnValueOnce(new Promise<Shown>((r) => (resolve = r)));
    let pending: Promise<string | null> = Promise.resolve(null);
    act(() => {
      pending = hook.result.current.start("orders");
    });
    await act(async () => {
      await hook.result.current.toggle("src/", true);
    });
    await act(async () => {
      resolve(tried([]));
      await pending;
    });
    // The newer try wins: no box opened in the old one, and the backend keeps the newer.
    expect(api.trySuggestion).not.toHaveBeenCalledWith("users", expect.anything(), { id: "src/", opening: true });
    expect(hook.result.current.tried).toBe("orders");
  });

  it("does not clear the canvas when the try is dropped while Back waits for the backend", async () => {
    const { api, clear, hook } = setup(null);
    await act(async () => {
      await hook.result.current.start("users");
    });
    let release: (v: null) => void = () => {};
    vi.mocked(api.stopTrying).mockReturnValueOnce(new Promise<null>((r) => (release = r)));
    let pending: Promise<boolean> = Promise.resolve(true);
    act(() => {
      pending = hook.result.current.back();
    });
    // Another use case takes the canvas meanwhile: its diagram must stay.
    act(() => {
      hook.result.current.drop();
    });
    await act(async () => {
      release(null);
      await pending;
    });
    expect(clear).not.toHaveBeenCalled();
  });

  it("owns the canvas from the moment a try starts, until Back or a drop", async () => {
    const { api, hook } = setup();
    expect(hook.result.current.owns()).toBe(false);
    let resolve: (s: Shown) => void = () => {};
    vi.mocked(api.trySuggestion).mockReturnValueOnce(new Promise<Shown>((r) => (resolve = r)));
    let pending: Promise<string | null> = Promise.resolve(null);
    act(() => {
      pending = hook.result.current.start("users");
    });
    // Not yet tried, but a toggle of the saved use case must not land over the try.
    expect(hook.result.current.tried).toBeNull();
    expect(hook.result.current.owns()).toBe(true);
    await act(async () => {
      resolve(tried([]));
      await pending;
    });
    expect(hook.result.current.owns()).toBe(true);
    await act(async () => {
      await hook.result.current.back();
    });
    expect(hook.result.current.owns()).toBe(false);
    await act(async () => {
      await hook.result.current.start("orders");
    });
    act(() => {
      hook.result.current.drop();
    });
    expect(hook.result.current.owns()).toBe(false);
  });

  it("owns nothing once a pending try is dropped, before its answer comes", () => {
    const { api, hook } = setup();
    vi.mocked(api.trySuggestion).mockReturnValueOnce(new Promise<Shown>(() => {}));
    act(() => {
      void hook.result.current.start("users");
    });
    act(() => {
      hook.result.current.drop();
    });
    // Another use case took the canvas: its boxes open again.
    expect(hook.result.current.owns()).toBe(false);
  });

  it("owns nothing after a try that could not run", async () => {
    const { api, hook } = setup();
    vi.mocked(api.trySuggestion).mockRejectedValueOnce("entry not found");
    await act(async () => {
      await hook.result.current.start("users");
    });
    expect(hook.result.current.owns()).toBe(false);
  });

  it("Back says it was superseded when a drop comes while it waits", async () => {
    const { api, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    let release: (v: null) => void = () => {};
    vi.mocked(api.stopTrying).mockReturnValueOnce(new Promise<null>((r) => (release = r)));
    let pending: Promise<boolean> = Promise.resolve(true);
    act(() => {
      pending = hook.result.current.back();
    });
    act(() => {
      hook.result.current.drop();
    });
    let done: boolean | null = null;
    await act(async () => {
      release(null);
      done = await pending;
    });
    expect(done).toBe(false);
  });

  it("Back says it went through, also when nothing was tried", async () => {
    const { hook } = setup();
    let done: boolean | null = null;
    await act(async () => {
      done = await hook.result.current.back();
    });
    expect(done).toBe(true);
    await act(async () => {
      await hook.result.current.start("users");
    });
    await act(async () => {
      done = await hook.result.current.back();
    });
    expect(done).toBe(true);
  });

  it("clears the canvas when the diagram from before fails to draw on Back", async () => {
    const { show, clear, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    show.mockRejectedValueOnce(new Error("layout failed"));
    let error: unknown = null;
    await act(async () => {
      await hook.result.current.back().catch((e: unknown) => (error = e));
    });
    // The try must not stay on screen once it is no longer tried: it would be saved as the use case.
    expect(error).toEqual(new Error("layout failed"));
    expect(clear).toHaveBeenCalled();
    expect(hook.result.current.tried).toBeNull();
  });
  it("lets the try go when dropped before its diagram is rendered as tried", async () => {
    const { api, hook } = setup();
    let kept: Dropped = null;
    await act(async () => {
      const h = hook.result.current;
      await h.start("users");
      // Same tick as the try was shown: `tried` is set, but not rendered yet.
      kept = h.drop();
    });
    expect(kept).toEqual({ open: ["."], sel: null });
    expect(api.stopTrying).toHaveBeenCalled();
    expect(hook.result.current.tried).toBeNull();
    expect(hook.result.current.owns()).toBe(false);
  });

  it("puts the diagram back on a Back that comes before the try is rendered as tried", async () => {
    const { api, show, hook } = setup();
    await act(async () => {
      const h = hook.result.current;
      await h.start("users");
      await h.back();
    });
    expect(api.stopTrying).toHaveBeenCalled();
    expect(show).toHaveBeenLastCalledWith(before, ["."], expect.any(Function));
    expect(hook.result.current.tried).toBeNull();
    expect(hook.result.current.owns()).toBe(false);
  });

  it("puts back the selection from before the try on Back, and starts the try with none", async () => {
    const { hook } = setup();
    act(() => {
      hook.result.current.setSel({ kind: "box", id: "a.ts#f" });
    });
    await act(async () => {
      await hook.result.current.start("users");
    });
    // The try's diagram does not hold the saved use case's box.
    expect(hook.result.current.sel).toBeNull();
    act(() => {
      hook.result.current.setSel({ kind: "box", id: "src/" });
    });
    await act(async () => {
      await hook.result.current.start("orders");
    });
    // Nor does the next try's hold what was picked in the one before.
    expect(hook.result.current.sel).toBeNull();
    await act(async () => {
      await hook.result.current.back();
    });
    // What was picked in a try is not saved to the use case: the selection from before comes back.
    expect(hook.result.current.sel).toEqual({ kind: "box", id: "a.ts#f" });
  });

  it("lets the backend's copy go when a first try's diagram fails to lay out", async () => {
    const { api, show, hook } = setup();
    show.mockRejectedValueOnce(new Error("layout failed"));
    let got: string | null = null;
    await act(async () => {
      got = await hook.result.current.start("users");
    });
    // The backend kept the run before the layout failed: the Inspector must not ask about it.
    expect(got).toBe("Error: layout failed");
    expect(api.stopTrying).toHaveBeenCalledOnce();
    expect(hook.result.current.tried).toBeNull();
    expect(hook.result.current.owns()).toBe(false);
  });

  it("ends the preview when a replacing try fails to lay out", async () => {
    const { api, show, hook } = setup();
    await act(async () => {
      await hook.result.current.start("users");
    });
    show.mockRejectedValueOnce(new Error("layout failed"));
    let got: string | null = null;
    await act(async () => {
      got = await hook.result.current.start("orders");
      await ticks();
    });
    // The backend holds the new try while the old one is on screen: Back puts the diagram from before back.
    expect(got).toBe("Error: layout failed");
    expect(api.stopTrying).toHaveBeenCalledOnce();
    expect(show).toHaveBeenLastCalledWith(before, ["."], expect.any(Function));
    expect(hook.result.current.tried).toBeNull();
    expect(hook.result.current.owns()).toBe(false);
  });
});
