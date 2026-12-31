// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { sinceOf } from "../../model/since";
import { commit, comparison } from "../../model/test-data";
import type { Diagnostics, UnknownCall } from "../../types";
import { DataSet } from "../DataSet";
import { DiagnosticsPanel } from "./DiagnosticsPanel";
import { fakeUi, renderInUi } from "../test-ui";
import { RenameDatum } from "./RenameDatum";
import { SinceSummary } from "./SinceSummary";

afterEach(cleanup);

describe("DataSet", () => {
  it("shows the first items and how many more, and all of them on request", async () => {
    renderInUi(<DataSet items={["a", "b", "c", "d", "e"]} />);
    expect(screen.getAllByRole("button").map((b) => b.textContent)).toEqual(["a", "b", "c", ", +2"]);
    await userEvent.click(screen.getByText(", +2"));
    expect(screen.getAllByRole("button").map((b) => b.textContent)).toEqual(["a", "b", "c", "d", "e"]);
  });

  it("traces a datum when it is clicked, and marks the traced one", async () => {
    const ui = fakeUi({ trace: { datum: "b", path: { upstream: ["a"], downstream: [] } } });
    renderInUi(<DataSet items={["a", "b", "c"]} />, ui);
    await userEvent.click(screen.getByTitle("Trace c"));
    expect(ui.pickDatum).toHaveBeenCalledWith("c");
    expect(screen.getByText("b").className).toBe("datum m-datum");
    expect(screen.getByText("a").className).toBe("datum m-path");
    expect(screen.getByText("c").className).toBe("datum m-faded");
  });

  it("is ∅ when empty", () => {
    renderInUi(<DataSet items={[]} />);
    expect(screen.getByText("∅")).toBeTruthy();
  });
});

describe("RenameDatum", () => {
  it("saves a name, and closes when it took", async () => {
    const ui = fakeUi();
    renderInUi(<RenameDatum datum="user#2" />, ui);
    await userEvent.click(screen.getByRole("button", { name: "Rename" }));
    const field = screen.getByLabelText("Name on every line");
    expect(field).toHaveProperty("value", "user");
    await userEvent.clear(field);
    await userEvent.type(field, "account{Enter}");
    expect(ui.rename).toHaveBeenCalledWith("user#2", "account");
    expect(screen.getByRole("button", { name: "Rename" })).toBeTruthy();
  });

  it("keeps the form open and says why when the name is refused", async () => {
    const ui = fakeUi({ rename: vi.fn(() => Promise.resolve("that name is taken")) });
    renderInUi(<RenameDatum datum="user" />, ui);
    await userEvent.click(screen.getByRole("button", { name: "Rename" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect((await screen.findByRole("alert")).textContent).toBe("that name is taken");
    expect(screen.getByLabelText("Name on every line").getAttribute("aria-invalid")).toBe("true");
  });

  it("gives back the code's name", async () => {
    const ui = fakeUi();
    renderInUi(<RenameDatum datum="user" />, ui);
    await userEvent.click(screen.getByRole("button", { name: "Rename" }));
    await userEvent.click(screen.getByRole("button", { name: "Use the code's name" }));
    expect(ui.rename).toHaveBeenCalledWith("user", "");
  });
});

describe("SinceSummary", () => {
  it("counts what differs and lists what is gone", () => {
    const since = sinceOf(
      commit("abcdef0123", "Older"),
      comparison({
        boxes: [{ id: "old", label: "oldFn", kind: "function", change: "removed", parent: null }],
        exchanges: [{ change: "removed", id: null, asker: "a", answerer: "b", given: [], got: [], was_given: ["x"], was_got: ["y"] }],
      }),
    );
    render(<SinceSummary since={since} label={(id) => id.toUpperCase()} onSelect={() => {}} />);
    expect(screen.getByText("0 new and 0 changed boxes, 0 new and 0 changed lines, 2 gone.")).toBeTruthy();
    const gone = screen.getAllByText(/oldFn|A → B/);
    expect(gone.map((g) => g.textContent)).toEqual(["oldFn function", "A → BExchange {x} For {y}"]);
    expect(within(gone[1]).getByText("Exchange {x} For {y}")).toBeTruthy();
  });
});

describe("DiagnosticsPanel", () => {
  const diag: Diagnostics = { files: 3, broken: [], imports: 2, resolved: 2, unresolved: [], packages: 1, stages: [] };
  const call = (site: string, fn: string): UnknownCall => ({
    site,
    box_id: "b",
    keys: [{ module: "openai", function: fn }],
    callee: "client.go",
    args: [],
    starts: [],
  });

  it("lists the calls Flowmap cannot see into, each with a way to teach it", async () => {
    const onTeach = vi.fn();
    const unknown = [call("a.ts:3", "OpenAI.responses.create"), call("a.ts:9", "OpenAI.files.list")];
    render(
      <DiagnosticsPanel diag={diag} view={null} stale={null} unknown={unknown} onTeach={onTeach} onStart={() => {}} onClose={() => {}} />,
    );
    expect(screen.getByRole("heading", { name: "Calls Flowmap cannot see into 2" })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Teach openai OpenAI.files.list" }));
    expect(onTeach).toHaveBeenCalledWith(unknown[1]);
  });

  it("lists what no longer holds of the groups, the words between backticks as code", () => {
    const groups = [{ group: "Persistence", problem: "`legacy` matches nothing in `src/`" }];
    render(<DiagnosticsPanel diag={diag} view={null} stale={null} unknown={[]} groups={groups} onTeach={() => {}} onClose={() => {}} />);
    expect(screen.getByRole("heading", { name: "Groups" })).toBeTruthy();
    const item = screen.getByText("Persistence").closest("li");
    expect(item?.textContent).toBe("Persistence: legacy matches nothing in src/");
    expect([...(item?.querySelectorAll("code") ?? [])].map((c) => c.textContent)).toEqual(["legacy", "src/"]);
  });

  it("has no Groups heading when every group holds", () => {
    render(<DiagnosticsPanel diag={diag} view={null} stale={null} unknown={[]} onTeach={() => {}} onClose={() => {}} />);
    expect(screen.queryByRole("heading", { name: "Groups" })).toBeNull();
  });

  it("offers to start a use case from a function a call is handed", async () => {
    const onStart = vi.fn();
    const job = { ...call("w.ts:7", "Queue.process"), args: ['"digest"', "async (job) => {…}"] };
    const handed = { ...job, starts: [{ arg: 1, entry: "w.ts#main", site: "w.ts:digest" }] };
    render(
      <DiagnosticsPanel
        diag={diag}
        view={null}
        stale={null}
        unknown={[handed, call("a.ts:3", "x")]}
        onTeach={() => {}}
        onStart={onStart}
        onClose={() => {}}
      />,
    );
    expect(screen.getAllByRole("button", { name: /^Start/ })).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Start here: openai Queue.process" }));
    expect(onStart).toHaveBeenCalledWith({ kind: "call", site: "w.ts:7", key: handed.keys[0], arg: 1 });
  });

  it("offers no start while starting is off", () => {
    const handed = { ...call("w.ts:7", "Queue.process"), starts: [{ arg: 1, entry: "w.ts#main", site: "w.ts:digest" }] };
    render(<DiagnosticsPanel diag={diag} view={null} stale={null} unknown={[handed]} onTeach={() => {}} onClose={() => {}} />);
    expect(screen.getByRole("button", { name: "Teach openai Queue.process" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Start/ })).toBeNull();
  });

  it("says when there are none", () => {
    render(<DiagnosticsPanel diag={diag} view={null} stale={null} unknown={[]} onTeach={() => {}} onStart={() => {}} onClose={() => {}} />);
    expect(screen.getByRole("heading", { name: "Calls Flowmap cannot see into 0" })).toBeTruthy();
    expect(screen.getByText("None: every call out of the workspace is in the catalog.")).toBeTruthy();
  });
});
