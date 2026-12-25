// @vitest-environment jsdom
import { act, renderHook, waitFor, type RenderHookResult } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { box, comparison, view } from "../model/test-data";
import type { CatalogRow, Preview, UnknownCall, View } from "../types";
import { useTeaching, type TeachApi, type Teaching } from "./useTeaching";

const call: UnknownCall = {
  site: "stage.ts:18",
  box_id: "f",
  keys: [{ module: "openai", function: "OpenAI.responses.create" }],
  callee: "client.responses.create",
  args: ["req"],
  starts: [],
};
const before = view({ boxes: [box("f")] });
const after = view({ boxes: [box("f"), box("actor:OpenAI", { kind: "actor", label: "OpenAI" })] });
const preview: Preview = {
  view: after,
  comparison: comparison({ boxes: [{ id: "actor:OpenAI", label: "OpenAI", kind: "actor", change: "added", parent: null }] }),
  covers_origin: true,
  matched_here: 1,
  gaps_before: 0,
  gaps_after: 0,
};

const row: CatalogRow = {
  kind: "ignore",
  index: 2,
  module: "clsx",
  function: "default",
  teach: { kind: "ignore", module: "clsx", function: "default" },
  text: '[[ignore]]\nmodule = "clsx"\nfunction = "default"',
  builtin: false,
};
// An entry opened from the Catalog panel: its call is the entry's own, never one the analysis lists.
const edited: UnknownCall = {
  site: "a.ts:3",
  box_id: "",
  keys: [{ module: "clsx", function: "default" }],
  callee: "clsx default",
  args: [],
  starts: [],
};

function api(over: Partial<TeachApi> = {}): TeachApi {
  return {
    unknownCalls: vi.fn(() => Promise.resolve([call])),
    previewEntry: vi.fn(() => Promise.resolve(preview)),
    saveEntry: vi.fn(() => Promise.resolve(true)),
    replaceEntry: vi.fn(() => Promise.resolve(true)),
    ...over,
  };
}

interface Props {
  readonly v: View | null;
  readonly scope: string;
  readonly visible?: boolean;
}

function setup(
  a: TeachApi,
  draw: (v: View, o: readonly string[]) => Promise<void> = () => Promise.resolve(),
): {
  show: ReturnType<typeof vi.fn>;
  hook: RenderHookResult<Teaching, Props>;
} {
  const show = vi.fn(draw);
  const hook = renderHook<Teaching, Props>(
    ({ v, scope, visible = true }) => useTeaching(a, { view: v, open: ["f"], show, enabled: true, scope, visible }),
    {
      initialProps: { v: before, scope: "case-a" },
    },
  );
  return { show, hook };
}

describe("useTeaching", () => {
  it("reads the calls Flowmap cannot see into for the view on screen", async () => {
    const a = api();
    const { hook } = setup(a);
    await waitFor(() => {
      expect(hook.result.current.unknown).toEqual([call]);
    });
  });

  it("shows the preview with its marks, and Back puts the diagram back", async () => {
    const a = api();
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    let got: Preview | string | null = "";
    await act(async () => {
      got = await hook.result.current.preview("[[ignore]]");
    });
    expect(got).toBe(preview);
    expect(a.previewEntry).toHaveBeenCalledWith("[[ignore]]", "stage.ts:18", call.keys[0], ["f"]);
    expect(show).toHaveBeenLastCalledWith(after, ["f"], expect.any(Function));
    expect(hook.result.current.since?.boxes.get("actor:OpenAI")).toBe("added");
    expect(hook.result.current.previewing).toBe(true);
    hook.rerender({ v: after, scope: "case-a" });
    await act(async () => {
      await hook.result.current.back();
    });
    expect(show).toHaveBeenLastCalledWith(before, ["f"], undefined);
    expect(hook.result.current.since).toBeNull();
    // Find use cases waits on Back, so a tried suggestion's boxes open afterwards.
    expect(hook.result.current.previewing).toBe(false);
  });

  it("hands Back's guard to the redraw, so a run that overtook it is not drawn over", async () => {
    const a = api();
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    const current = (): boolean => false;
    await act(async () => {
      await hook.result.current.back(current);
    });
    expect(show).toHaveBeenLastCalledWith(before, ["f"], current);
    expect(hook.result.current.previewing).toBe(false);
  });

  it("says it is restoring while Back's redraw is on its way: the preview's boxes are still on screen", async () => {
    const a = api();
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    // The second Back's guard says no (a run overtook it): its restore still ends.
    for (const current of [undefined, (): boolean => false]) {
      await act(async () => {
        await hook.result.current.preview("[[ignore]]");
      });
      expect(hook.result.current.restoring).toBe(false);
      let redrawn = (): void => {};
      show.mockReturnValueOnce(
        new Promise<void>((resolve) => {
          redrawn = resolve;
        }),
      );
      let back: Promise<void> = Promise.resolve();
      act(() => {
        back = hook.result.current.back(current);
      });
      expect(hook.result.current.previewing).toBe(false);
      expect(hook.result.current.restoring).toBe(true);
      await act(async () => {
        redrawn();
        await back;
      });
      expect(hook.result.current.restoring).toBe(false);
    }
  });

  it("drop then Back in the same tick draws nothing: another project's diagram does not come back", async () => {
    const a = api();
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    show.mockClear();
    const { drop, back } = hook.result.current;
    await act(async () => {
      drop();
      await back(() => true);
    });
    expect(show).not.toHaveBeenCalled();
    expect(hook.result.current.previewing).toBe(false);
  });

  it("does not read the calls again while a preview is on screen", async () => {
    const a = api();
    const { hook } = setup(a);
    await waitFor(() => {
      expect(a.unknownCalls).toHaveBeenCalledTimes(1);
    });
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    hook.rerender({ v: after, scope: "case-a" });
    expect(a.unknownCalls).toHaveBeenCalledTimes(1);
  });

  it("saves, then leaves the redraw to the update the save starts", async () => {
    const a = api();
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    show.mockClear();
    let saved: { current: boolean } | string = "x";
    await act(async () => {
      saved = await hook.result.current.save("[[ignore]]");
    });
    expect(saved).toEqual({ current: true });
    expect(a.saveEntry).toHaveBeenCalledWith("[[ignore]]", "stage.ts:18");
    expect(show).not.toHaveBeenCalled();
    expect(hook.result.current.teaching).toBeNull();
    expect(hook.result.current.previewing).toBe(false);
  });

  it("lets go of the call and the preview when another use case opens, without redrawing", async () => {
    const a = api();
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    show.mockClear();
    hook.rerender({ v: before, scope: "case-b" });
    expect(hook.result.current.teaching).toBeNull();
    expect(hook.result.current.previewing).toBe(false);
    expect(show).not.toHaveBeenCalled();
  });

  it("lets the preview go without redrawing when a re-analysis replaces the diagram", async () => {
    const a = api();
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    show.mockClear();
    act(() => {
      hook.result.current.drop();
    });
    expect(hook.result.current.previewing).toBe(false);
    expect(hook.result.current.teaching).toBe(call);
    expect(show).not.toHaveBeenCalled();
  });

  it("resets without redrawing the diagram the preview was over", async () => {
    let resolve: (p: Preview) => void = () => {};
    const a = api();
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    vi.mocked(a.previewEntry).mockImplementationOnce(
      () =>
        new Promise<Preview>((r) => {
          resolve = r;
        }),
    );
    let pending: Promise<Preview | string | null> = Promise.resolve("");
    act(() => {
      pending = hook.result.current.preview("[[ignore]]");
    });
    show.mockClear();
    act(() => {
      hook.result.current.reset();
    });
    let landed: Preview | string | null = "";
    await act(async () => {
      resolve(preview);
      landed = await pending;
    });
    // Let go before it landed: no preview and no error.
    expect(landed).toBeNull();
    expect(show).not.toHaveBeenCalled();
    expect(hook.result.current.teaching).toBeNull();
    expect(hook.result.current.editing).toBeNull();
    expect(hook.result.current.previewing).toBe(false);
  });

  it("lets go of the call and the preview when the analysis goes away", async () => {
    const a = api();
    const { hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    hook.rerender({ v: null, scope: "case-a" });
    expect(hook.result.current.teaching).toBeNull();
    expect(hook.result.current.previewing).toBe(false);
  });

  it("shows only the latest preview when the use case changed while one was pending", async () => {
    const first = view({ boxes: [box("first")] });
    const second = view({ boxes: [box("second")] });
    const pending: ((p: Preview) => void)[] = [];
    const a = api({
      previewEntry: vi.fn(
        () =>
          new Promise<Preview>((resolve) => {
            pending.push(resolve);
          }),
      ),
    });
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    let one: Promise<Preview | string | null> = Promise.resolve("");
    act(() => {
      one = hook.result.current.preview("[[ignore]]");
    });
    hook.rerender({ v: before, scope: "case-b" });
    act(() => {
      hook.result.current.start(call);
    });
    let two: Promise<Preview | string | null> = Promise.resolve("");
    act(() => {
      two = hook.result.current.preview("[[ignore]]");
    });
    await act(async () => {
      pending[1]?.({ ...preview, view: second });
      await two;
      pending[0]?.({ ...preview, view: first });
      await one;
    });
    expect(show).toHaveBeenCalledTimes(1);
    expect(show).toHaveBeenLastCalledWith(second, ["f"], expect.any(Function));
    expect(hook.result.current.previewing).toBe(true);
  });

  it("shows nothing when teaching stopped while a preview was pending", async () => {
    let resolve: (p: Preview) => void = () => {};
    const a = api({
      previewEntry: vi.fn(
        () =>
          new Promise<Preview>((r) => {
            resolve = r;
          }),
      ),
    });
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    let one: Promise<Preview | string | null> = Promise.resolve("");
    act(() => {
      one = hook.result.current.preview("[[ignore]]");
    });
    await act(async () => {
      await hook.result.current.stop();
    });
    await act(async () => {
      resolve(preview);
      await one;
    });
    expect(show).not.toHaveBeenCalled();
    expect(hook.result.current.previewing).toBe(false);
  });

  it("shows nothing when another call was picked while a preview was pending", async () => {
    let resolve: (p: Preview) => void = () => {};
    const a = api({
      previewEntry: vi.fn(
        () =>
          new Promise<Preview>((r) => {
            resolve = r;
          }),
      ),
    });
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    let one: Promise<Preview | string | null> = Promise.resolve("");
    act(() => {
      one = hook.result.current.preview("[[ignore]]");
    });
    act(() => {
      hook.result.current.start({ ...call, site: "stage.ts:30" });
    });
    await act(async () => {
      resolve(preview);
      await one;
    });
    expect(show).not.toHaveBeenCalled();
    expect(hook.result.current.previewing).toBe(false);
  });

  it("shows nothing when Back was pressed while a preview was pending", async () => {
    let resolve: (p: Preview) => void = () => {};
    const a = api({
      previewEntry: vi.fn(
        () =>
          new Promise<Preview>((r) => {
            resolve = r;
          }),
      ),
    });
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    let one: Promise<Preview | string | null> = Promise.resolve("");
    act(() => {
      one = hook.result.current.preview("[[ignore]]");
    });
    await act(async () => {
      await hook.result.current.back();
    });
    let got: Preview | string | null = "";
    await act(async () => {
      resolve(preview);
      got = await one;
    });
    expect(got).toBeNull();
    expect(show).not.toHaveBeenCalled();
    expect(hook.result.current.previewing).toBe(false);
    expect(hook.result.current.teaching).toBe(call);
  });

  it("puts the diagram back when Back is pressed while the preview is being drawn", async () => {
    let drawn: () => void = () => {};
    const { show, hook } = setup(api(), (v) =>
      v === after
        ? new Promise<void>((r) => {
            drawn = r;
          })
        : Promise.resolve(),
    );
    act(() => {
      hook.result.current.start(call);
    });
    let one: Promise<Preview | string | null> = Promise.resolve("");
    act(() => {
      one = hook.result.current.preview("[[ignore]]");
    });
    await waitFor(() => {
      expect(show).toHaveBeenCalledWith(after, ["f"], expect.any(Function));
    });
    let back: Promise<void> = Promise.resolve();
    act(() => {
      back = hook.result.current.back();
    });
    let got: Preview | string | null = "";
    await act(async () => {
      drawn();
      got = await one;
      await back;
    });
    expect(got).toBeNull();
    expect(show).toHaveBeenLastCalledWith(before, ["f"], undefined);
    expect(hook.result.current.previewing).toBe(false);
  });

  it("does not draw the old diagram on Back after an update let a drawing preview go", async () => {
    let drawn: () => void = () => {};
    const { show, hook } = setup(api(), (v) =>
      v === after
        ? new Promise<void>((r) => {
            drawn = r;
          })
        : Promise.resolve(),
    );
    act(() => {
      hook.result.current.start(call);
    });
    let one: Promise<Preview | string | null> = Promise.resolve("");
    act(() => {
      one = hook.result.current.preview("[[ignore]]");
    });
    await waitFor(() => {
      expect(show).toHaveBeenCalledWith(after, ["f"], expect.any(Function));
    });
    act(() => {
      hook.result.current.drop();
    });
    let back: Promise<void> = Promise.resolve();
    act(() => {
      back = hook.result.current.back();
    });
    await act(async () => {
      drawn();
      await one;
      await back;
    });
    expect(show).toHaveBeenCalledTimes(1);
  });

  it("gives back no error for a preview let go before its drawing failed", async () => {
    let fail: (e: Error) => void = () => {};
    const { show, hook } = setup(api(), (v) =>
      v === after
        ? new Promise<void>((_, r) => {
            fail = r;
          })
        : Promise.resolve(),
    );
    act(() => {
      hook.result.current.start(call);
    });
    let one: Promise<Preview | string | null> = Promise.resolve("");
    act(() => {
      one = hook.result.current.preview("[[ignore]]");
    });
    await waitFor(() => {
      expect(show).toHaveBeenCalledWith(after, ["f"], expect.any(Function));
    });
    act(() => {
      hook.result.current.drop();
    });
    let got: Preview | string | null = "";
    await act(async () => {
      fail(new Error("layout failed"));
      got = await one;
    });
    expect(got).toBeNull();
  });

  it("puts the diagram back when a save's re-analysis drew nothing", async () => {
    const a = api({ saveEntry: vi.fn(() => Promise.resolve(false)) });
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    show.mockClear();
    let saved: { current: boolean } | string = "x";
    await act(async () => {
      saved = await hook.result.current.save("[[ignore]]");
    });
    expect(saved).toEqual({ current: true });
    expect(show).toHaveBeenCalledWith(before, ["f"]);
    expect(hook.result.current.teaching).toBeNull();
    expect(hook.result.current.previewing).toBe(false);
  });

  it("puts the diagram back and stops teaching when the Teach panel is no longer on screen", async () => {
    const a = api();
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    hook.rerender({ v: after, scope: "case-a" });
    show.mockClear();
    await act(async () => {
      hook.rerender({ v: after, scope: "case-a", visible: false });
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(show).toHaveBeenCalledWith(before, ["f"], undefined);
    });
    expect(hook.result.current.previewing).toBe(false);
    expect(hook.result.current.teaching).toBeNull();
  });

  it("makes a Back after the panel went away wait for the diagram that is being put back", async () => {
    // Removing the use case waits on Back: a restoration landing after the removal would draw the removed one.
    const a = api();
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      await hook.result.current.preview("[[ignore]]");
    });
    let redrawn = (): void => {};
    const pending = new Promise<void>((resolve) => {
      redrawn = resolve;
    });
    show.mockReturnValue(pending);
    await act(async () => {
      hook.rerender({ v: after, scope: "case-a", visible: false });
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(show).toHaveBeenCalledWith(before, ["f"], undefined);
    });
    let done = false;
    let waited: Promise<void> = Promise.resolve();
    act(() => {
      waited = hook.result.current.back().then(() => {
        done = true;
      });
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(done).toBe(false);
    await act(async () => {
      redrawn();
      await waited;
    });
    expect(done).toBe(true);
    expect(show).toHaveBeenCalledTimes(2);
  });

  it("replaces the call taught with the one read again after an update, keeping the session", async () => {
    const fresh: UnknownCall = { ...call, keys: [...call.keys] };
    const a = api();
    const { hook } = setup(a);
    await waitFor(() => {
      expect(a.unknownCalls).toHaveBeenCalledTimes(1);
    });
    act(() => {
      hook.result.current.start(call);
    });
    vi.mocked(a.unknownCalls).mockResolvedValue([fresh]);
    hook.rerender({ v: view({ boxes: [box("f")] }), scope: "case-a" });
    await waitFor(() => {
      expect(hook.result.current.teaching).toBe(fresh);
    });
  });

  it("lets go of the call when an update changes its arguments, its keys or takes it away", async () => {
    const a = api();
    const { hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    vi.mocked(a.unknownCalls).mockResolvedValue([{ ...call, args: ["other", "req"] }]);
    hook.rerender({ v: view({ boxes: [box("f")] }), scope: "case-a" });
    await waitFor(() => {
      expect(hook.result.current.teaching).toBeNull();
    });
    act(() => {
      hook.result.current.start(call);
    });
    vi.mocked(a.unknownCalls).mockResolvedValue([{ ...call, keys: [{ module: "@acme/openai", function: "OpenAI.responses.create" }] }]);
    hook.rerender({ v: view({ boxes: [box("h")] }), scope: "case-a" });
    await waitFor(() => {
      expect(hook.result.current.teaching).toBeNull();
    });
    act(() => {
      hook.result.current.start(call);
    });
    vi.mocked(a.unknownCalls).mockResolvedValue([]);
    hook.rerender({ v: view({ boxes: [box("g")] }), scope: "case-a" });
    await waitFor(() => {
      expect(hook.result.current.teaching).toBeNull();
    });
  });

  it("hands show a guard that turns false once the preview being laid out is let go", async () => {
    const { show, hook } = setup(api(), () => new Promise<void>(() => {}));
    act(() => {
      hook.result.current.start(call);
    });
    act(() => {
      void hook.result.current.preview("[[ignore]]");
    });
    await waitFor(() => {
      expect(show).toHaveBeenCalledTimes(1);
    });
    const current = show.mock.calls[0]?.[2] as (() => boolean) | undefined;
    expect(current?.()).toBe(true);
    hook.rerender({ v: before, scope: "case-b" });
    expect(current?.()).toBe(false);
  });

  it("leaves another call alone when a save finishes after it was started", async () => {
    let finish: (redrawn: boolean) => void = () => {};
    const a = api({
      saveEntry: vi.fn(
        () =>
          new Promise<boolean>((resolve) => {
            finish = resolve;
          }),
      ),
    });
    const other: UnknownCall = { ...call, site: "stage.ts:30" };
    const { show, hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    let saved: Promise<{ current: boolean } | string> = Promise.resolve("");
    act(() => {
      saved = hook.result.current.save("[[ignore]]");
    });
    await act(async () => {
      await hook.result.current.stop();
    });
    act(() => {
      hook.result.current.start(other);
    });
    show.mockClear();
    await act(async () => {
      finish(false);
      expect(await saved).toEqual({ current: false });
    });
    expect(hook.result.current.teaching).toBe(other);
    expect(show).not.toHaveBeenCalled();
  });

  it("still counts a save as current when its own update took the call away first", async () => {
    let finish: (redrawn: boolean) => void = () => {};
    const a = api({
      saveEntry: vi.fn(
        () =>
          new Promise<boolean>((resolve) => {
            finish = resolve;
          }),
      ),
    });
    const { hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    let saved: Promise<{ current: boolean } | string> = Promise.resolve("");
    act(() => {
      saved = hook.result.current.save("[[ignore]]");
    });
    // The save's re-analysis lands before the save does: the call is covered now, so it is gone.
    vi.mocked(a.unknownCalls).mockResolvedValue([]);
    hook.rerender({ v: view({ boxes: [box("f")] }), scope: "case-a" });
    await waitFor(() => {
      expect(hook.result.current.teaching).toBeNull();
    });
    await act(async () => {
      finish(true);
      expect(await saved).toEqual({ current: true });
    });
  });

  it("gives back why a preview or a save failed", async () => {
    const a = api({
      previewEntry: vi.fn(() => Promise.reject(new Error("write exactly one entry, not 0"))),
      saveEntry: vi.fn(() => Promise.reject(new Error("catalog.toml: bad"))),
    });
    const { hook } = setup(a);
    act(() => {
      hook.result.current.start(call);
    });
    await act(async () => {
      expect(await hook.result.current.preview("")).toBe("Error: write exactly one entry, not 0");
      expect(await hook.result.current.save("")).toBe("Error: catalog.toml: bad");
    });
  });

  it("saves an edited entry in place of the one it started from", async () => {
    const a = api();
    const { hook } = setup(a);
    act(() => {
      hook.result.current.start({ ...call, site: "a.ts:3" }, row);
    });
    expect(hook.result.current.editing).toBe(row);
    await act(async () => {
      await hook.result.current.save("[[fluent]]");
    });
    expect(a.saveEntry).not.toHaveBeenCalled();
    expect(a.replaceEntry).toHaveBeenCalledWith("ignore", 2, row.text, "[[fluent]]", "a.ts:3");
    expect(hook.result.current.editing).toBeNull();
    expect(hook.result.current.teaching).toBeNull();
  });

  it("keeps an entry being edited when an update reads calls its own call is not among", async () => {
    const a = api();
    const { hook } = setup(a);
    await waitFor(() => {
      expect(a.unknownCalls).toHaveBeenCalledTimes(1);
    });
    act(() => {
      hook.result.current.start(edited, row);
    });
    vi.mocked(a.unknownCalls).mockResolvedValue([]);
    hook.rerender({ v: view({ boxes: [box("f")] }), scope: "case-a" });
    await waitFor(() => {
      expect(a.unknownCalls).toHaveBeenCalledTimes(2);
    });
    await act(() => Promise.resolve());
    expect(hook.result.current.teaching).toBe(edited);
    expect(hook.result.current.editing).toBe(row);
  });

  it("keeps an entry being edited when a read pending as Edit opened lands", async () => {
    let land: (u: UnknownCall[]) => void = () => undefined;
    const a = api({ unknownCalls: vi.fn(() => new Promise<UnknownCall[]>((r) => (land = r))) });
    const { hook } = setup(a);
    act(() => {
      hook.result.current.start(edited, row);
    });
    await act(async () => {
      land([call]);
      await Promise.resolve();
    });
    expect(hook.result.current.unknown).toEqual([call]);
    expect(hook.result.current.teaching).toBe(edited);
    expect(hook.result.current.editing).toBe(row);
  });
});
