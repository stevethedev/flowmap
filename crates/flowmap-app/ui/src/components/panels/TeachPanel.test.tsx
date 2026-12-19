// @vitest-environment jsdom
import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { comparison, view } from "../../model/test-data";
import type { Key, Preview, Reach, Teach, UnknownCall } from "../../types";
import { formOf } from "../../model/catalog";
import { TeachPanel } from "./TeachPanel";

afterEach(cleanup);

const call: UnknownCall = {
  site: "stage.ts:18",
  box_id: "stage.ts#SummaryStage.handle",
  keys: [
    { module: "openai", function: "OpenAI.responses.create" },
    { module: "openai", function: "OpenAI.*.*" },
  ],
  callee: "this.#client.responses.create",
  args: ["{ input: job.title }", "options"],
  starts: [],
};

const preview = (over: Partial<Preview> = {}): Preview => ({
  view: view(),
  comparison: comparison({ boxes: [{ id: "actor:OpenAI", label: "OpenAI", kind: "actor", change: "added", parent: null }] }),
  covers_origin: true,
  matched_here: 1,
  gaps_before: 0,
  gaps_after: 0,
  ...over,
});

type Fake = ReturnType<typeof vi.fn>;

interface Setup {
  onPreview?: (toml: string) => Promise<Preview | string | null>;
  toToml?: (e: Teach) => Promise<string>;
}

function setup(over: Setup = {}): Record<"onPreview" | "onSave" | "onBack", Fake> & { rerender: (previewing: boolean) => void } {
  const toToml = vi.fn(over.toToml ?? ((e: Teach): Promise<string> => Promise.resolve(`[[${e.kind}]]\nfunction = "${e.function}"\n`)));
  const reach = vi.fn((keys: Key[]) => Promise.resolve(keys.map((_, i): Reach => ({ calls: i + 1, files: 1, use_cases: 1 }))));
  const onPreview = vi.fn(over.onPreview ?? ((): Promise<Preview> => Promise.resolve(preview())));
  const onSave = vi.fn(() => Promise.resolve(null));
  const onBack = vi.fn();
  const panel = (previewing: boolean): React.JSX.Element => (
    <TeachPanel
      call={call}
      actors={["Database", "Queue"]}
      previewing={previewing}
      toToml={toToml}
      reach={reach}
      onPreview={onPreview}
      onSave={onSave}
      onBack={onBack}
      onClose={() => {}}
    />
  );
  const { rerender } = render(panel(true));
  return {
    onPreview,
    onSave,
    onBack,
    rerender: (previewing): void => {
      rerender(panel(previewing));
    },
  };
}

describe("TeachPanel", () => {
  it("shows the call and chooses nothing for the person", () => {
    setup();
    expect(screen.getByText("this.#client.responses.create")).toBeTruthy();
    expect(screen.getAllByRole("radio", { checked: true }).map((r) => r.getAttribute("value"))).toEqual(["0"]);
    expect(screen.getByText("Pick what the call does.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Preview" })).toHaveProperty("disabled", true);
  });

  it("says how far each key reaches", async () => {
    setup();
    expect(await screen.findByText("Every OpenAI.*.* · 2 calls in 1 file · 1 use case")).toBeTruthy();
  });

  it("previews a sink with the argument clicked in the code, then saves it", async () => {
    const { onPreview, onSave } = setup();
    await userEvent.click(screen.getByRole("radio", { name: "Sends data out to someone" }));
    await userEvent.type(screen.getByLabelText("Who it reaches"), "OpenAI");
    expect(screen.getByText("Click the argument it sends.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "{ input: job.title }" }));
    expect(screen.getByRole("button", { name: "{ input: job.title }" }).getAttribute("aria-pressed")).toBe("true");
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    expect(onPreview).toHaveBeenCalledWith('[[sink]]\nfunction = "OpenAI.responses.create"\n');
    expect(await screen.findByText("+1 actor (OpenAI)")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Save to catalog" }));
    expect(onSave).toHaveBeenCalledWith('[[sink]]\nfunction = "OpenAI.responses.create"\n');
  });

  it("keeps Save closed when the preview misses the call", async () => {
    setup({ onPreview: () => Promise.resolve(preview({ covers_origin: false, matched_here: 0 })) });
    await userEvent.click(screen.getByRole("radio", { name: "Nothing that matters" }));
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    expect(await screen.findByText("This entry matches no call here: pick a key the call has.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Save to catalog" })).toHaveProperty("disabled", true);
  });

  it("previews the TOML as edited by hand, and changing it takes the preview away", async () => {
    const { onPreview, onBack } = setup();
    await userEvent.click(screen.getByRole("radio", { name: "Nothing that matters" }));
    await userEvent.click(screen.getByText("Advanced: TOML"));
    const text = screen.getByLabelText("Catalog entry");
    await userEvent.clear(text);
    await userEvent.type(text, "[[[[fluent]]"); // `[[` types one `[`
    expect(screen.getByText("Edited by hand: the choices above no longer apply.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    expect(onPreview).toHaveBeenCalledWith("[[fluent]]");
    await screen.findByText("+1 actor (OpenAI)");
    await userEvent.type(text, " ");
    expect(onBack).toHaveBeenCalled();
    expect(screen.queryByText("+1 actor (OpenAI)")).toBeNull();
  });

  it("lets a pending preview go when the choices change", async () => {
    const { onBack } = setup({ onPreview: () => new Promise<Preview>(() => {}) });
    await userEvent.click(screen.getByRole("radio", { name: "Nothing that matters" }));
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    expect(onBack).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("radio", { name: "Returns the same object, for chaining" }));
    expect(onBack).toHaveBeenCalled();
  });

  it("offers Back, not Save, while a preview is pending", async () => {
    const { onBack } = setup({ onPreview: () => new Promise<Preview>(() => {}) });
    await userEvent.click(screen.getByRole("radio", { name: "Nothing that matters" }));
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    expect(screen.queryByRole("button", { name: "Save to catalog" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it("shows nothing, not even an error, for a preview that was let go", async () => {
    let land: (p: Preview | string | null) => void = () => {};
    const { onBack } = setup({
      onPreview: () =>
        new Promise((r) => {
          land = r;
        }),
    });
    await userEvent.click(screen.getByRole("radio", { name: "Nothing that matters" }));
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    await userEvent.click(screen.getByRole("radio", { name: "Returns the same object, for chaining" }));
    await act(async () => {
      land(null);
      await Promise.resolve();
    });
    expect(screen.queryByRole("alert")).toBeNull();
    // Nothing was shown, so the next change has no preview to take away.
    await userEvent.click(screen.getByRole("radio", { name: "Nothing that matters" }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it("says when the calls across use cases cannot be counted", async () => {
    render(
      <TeachPanel
        call={call}
        actors={[]}
        previewing={false}
        toToml={() => Promise.resolve("")}
        reach={() => Promise.reject(new Error("no project is open"))}
        onPreview={() => Promise.resolve("")}
        onSave={() => Promise.resolve(null)}
        onBack={() => {}}
        onClose={() => {}}
      />,
    );
    expect(await screen.findByText("Calls in other use cases could not be counted.")).toBeTruthy();
    expect(screen.queryByText("Counting calls across use cases…")).toBeNull();
  });

  it("shows only the TOML made from the choices on screen", async () => {
    const pending: ((t: string) => void)[] = [];
    setup({
      toToml: () =>
        new Promise<string>((resolve) => {
          pending.push(resolve);
        }),
    });
    await userEvent.click(screen.getByRole("radio", { name: "Nothing that matters" }));
    await userEvent.click(screen.getByText("Advanced: TOML"));
    const text = screen.getByLabelText<HTMLTextAreaElement>("Catalog entry");
    await act(async () => {
      pending[0]?.("[[ignore]]\n");
      await Promise.resolve();
    });
    expect(text.value).toBe("[[ignore]]\n");
    await userEvent.click(screen.getByRole("radio", { name: "Returns the same object, for chaining" }));
    expect(text.value).toBe("");
    expect(screen.getByRole("button", { name: "Preview" })).toHaveProperty("disabled", true);
    await act(async () => {
      pending[1]?.("[[fluent]]\n");
      await Promise.resolve();
    });
    expect(text.value).toBe("[[fluent]]\n");
  });

  it("offers Save only while the preview is on the canvas", async () => {
    const { rerender } = setup();
    await userEvent.click(screen.getByRole("radio", { name: "Nothing that matters" }));
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    expect(await screen.findByRole("button", { name: "Save to catalog" })).toBeTruthy();
    rerender(false);
    expect(screen.queryByRole("button", { name: "Save to catalog" })).toBeNull();
    expect(screen.queryByText("Preview, not saved")).toBeNull();
  });

  it("shows why a preview failed", async () => {
    setup({ onPreview: () => Promise.resolve("write exactly one entry, not 0") });
    await userEvent.click(screen.getByRole("radio", { name: "Nothing that matters" }));
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    expect((await screen.findByRole("alert")).textContent).toBe("write exactly one entry, not 0");
  });

  it("edits an entry: its choices filled in, and saved without a preview", async () => {
    const onSave = vi.fn(() => Promise.resolve(null));
    const teach: Teach = { kind: "exchange", module: "openai", function: "OpenAI.*.*", actor: "OpenAI" };
    render(
      <TeachPanel
        call={{ ...call, keys: [{ module: "openai", function: "OpenAI.*.*" }] }}
        initial={formOf(teach)}
        editing
        actors={[]}
        previewing={false}
        toToml={(e: Teach) => Promise.resolve(`[[${e.kind}]]\nfunction = "${e.function}"\n`)}
        reach={() => Promise.resolve([])}
        onPreview={() => Promise.resolve(preview())}
        onSave={onSave}
        onBack={() => {}}
        onClose={() => {}}
      />,
    );
    expect(screen.getByRole("heading", { name: "Edit a catalog entry" })).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Asks someone and gets an answer" })).toHaveProperty("checked", true);
    expect(screen.getByLabelText("Who it reaches")).toHaveProperty("value", "OpenAI");
    await userEvent.click(await screen.findByRole("button", { name: "Save changes" }));
    expect(onSave).toHaveBeenCalledWith('[[exchange]]\nfunction = "OpenAI.*.*"\n');
    // The project's catalog, the entry being edited in it, would win in a preview: none is offered.
    expect(screen.queryByRole("button", { name: "Preview" })).toBeNull();
  });

  it("counts no calls while editing: an entry's own calls are no longer unknown", async () => {
    const reach = vi.fn((keys: Key[]) => Promise.resolve(keys.map((): Reach => ({ calls: 0, files: 0, use_cases: 0 }))));
    const teach: Teach = { kind: "exchange", module: "openai", function: "OpenAI.*.*", actor: "OpenAI" };
    render(
      <TeachPanel
        call={{ ...call, keys: [{ module: "openai", function: "OpenAI.*.*" }] }}
        initial={formOf(teach)}
        editing
        actors={[]}
        previewing={false}
        toToml={(e: Teach) => Promise.resolve(`[[${e.kind}]]\nfunction = "${e.function}"\n`)}
        reach={reach}
        onPreview={() => Promise.resolve(preview())}
        onSave={() => Promise.resolve(null)}
        onBack={() => {}}
        onClose={() => {}}
      />,
    );
    await screen.findByRole("button", { name: "Save changes" });
    expect(reach).not.toHaveBeenCalled();
    expect(screen.getByText("Every OpenAI.*.*")).toBeTruthy();
    expect(screen.queryByText(/0 calls/)).toBeNull();
    expect(screen.queryByText(/Counting calls|could not be counted/)).toBeNull();
  });

  it("lets a sink send back to the use case's own actor, naming none", async () => {
    const toToml = vi.fn((e: Teach) => Promise.resolve(`[[${e.kind}]]\n`));
    const teach: Teach = { kind: "sink", module: "fastify", function: "FastifyReply.send", payload: 0, actor: null, target_arg: null };
    render(
      <TeachPanel
        call={{ ...call, keys: [{ module: "fastify", function: "FastifyReply.send" }] }}
        initial={formOf(teach)}
        editing
        actors={[]}
        previewing={false}
        toToml={toToml}
        reach={() => Promise.resolve([])}
        onPreview={() => Promise.resolve(preview())}
        onSave={() => Promise.resolve(null)}
        onBack={() => {}}
        onClose={() => {}}
      />,
    );
    const own = screen.getByRole("checkbox", { name: "Back to whoever started the use case" });
    expect(own).toHaveProperty("checked", true);
    expect(screen.queryByLabelText("Who it reaches")).toBeNull();
    await screen.findByRole("button", { name: "Save changes" });
    expect(toToml).toHaveBeenLastCalledWith(teach);
    await userEvent.click(own);
    expect(screen.getByLabelText("Who it reaches")).toBeTruthy();
    expect(screen.getByText("Name who it reaches, in one word: OpenAI, Database.")).toBeTruthy();
  });
});
