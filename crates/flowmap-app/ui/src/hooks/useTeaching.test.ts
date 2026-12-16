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
    expect(show).toHaveBeenLastCalledWith(after, ["f"]);
    expect(hook.result.current.since?.boxes.get("actor:OpenAI")).toBe("added");
    expect(hook.result.current.previewing).toBe(true);
    hook.rerender({ v: after, scope: "case-a" });
    await act(async () => {
      await hook.result.current.back();
    });
    expect(show).toHaveBeenLastCalledWith(before, ["f"]);
    expect(hook.result.current.since).toBeNull();
    // Find use cases waits on Back, so a tried suggestion's boxes open afterwards.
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
    let saved: string | null = "x";
    await act(async () => {
      saved = await hook.result.current.save("[[ignore]]");
    });
    expect(saved).toBeNull();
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
    expect(show).toHaveBeenLastCalledWith(second, ["f"]);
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
      expect(show).toHaveBeenCalledWith(after, ["f"]);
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
    expect(show).toHaveBeenLastCalledWith(before, ["f"]);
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
      expect(show).toHaveBeenCalledWith(after, ["f"]);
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
      expect(show).toHaveBeenCalledWith(after, ["f"]);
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
    let saved: string | null = "x";
    await act(async () => {
      saved = await hook.result.current.save("[[ignore]]");
    });
    expect(saved).toBeNull();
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
      expect(show).toHaveBeenCalledWith(before, ["f"]);
    });
    expect(hook.result.current.previewing).toBe(false);
    expect(hook.result.current.teaching).toBeNull();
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
    const row: CatalogRow = {
      kind: "ignore",
      index: 2,
      module: "clsx",
      function: "default",
      teach: { kind: "ignore", module: "clsx", function: "default" },
      text: "",
      builtin: false,
    };
    act(() => {
      hook.result.current.start({ ...call, site: "a.ts:3" }, row);
    });
    expect(hook.result.current.editing).toBe(row);
    await act(async () => {
      await hook.result.current.save("[[fluent]]");
    });
    expect(a.saveEntry).not.toHaveBeenCalled();
    expect(a.replaceEntry).toHaveBeenCalledWith("ignore", 2, { module: "clsx", function: "default" }, "[[fluent]]", "a.ts:3");
    expect(hook.result.current.editing).toBeNull();
    expect(hook.result.current.teaching).toBeNull();
  });
});
