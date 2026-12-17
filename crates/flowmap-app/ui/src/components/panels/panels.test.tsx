// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { sinceOf } from "../../model/since";
import { commit, comparison } from "../../model/test-data";
import type { Diagnostics, SuggestedUseCase, UnknownCall } from "../../types";
import { DataSet } from "../DataSet";
import { DiagnosticsPanel } from "./DiagnosticsPanel";
import { fakeUi, renderInUi } from "../test-ui";
import { RenameDatum } from "./RenameDatum";
import { SinceSummary } from "./SinceSummary";
import { SuggestionsPanel } from "./SuggestionsPanel";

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

describe("SuggestionsPanel", () => {
  const found: SuggestedUseCase[] = [
    { id: "r1", title: "POST /pay", entry: "routes.ts#pay", actor: "Client", site: null, at: "routes.ts:4" },
    { id: "q1", title: "Send email", entry: "email.ts#handle", actor: "Queue", site: null, at: "email.ts:9" },
  ];

  it("groups routes and queue stages, and filters them", async () => {
    render(<SuggestionsPanel found={found} onAdd={() => Promise.resolve(null)} onClose={() => {}} />);
    expect(screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent)).toEqual(["Routes 1", "Queue stages 1"]);
    await userEvent.type(screen.getByLabelText("Filter"), "email");
    expect(screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent)).toEqual(["Queue stages 1"]);
  });

  it("adds one, and shows the error if it fails", async () => {
    const onAdd = vi.fn(() => Promise.resolve("could not write .flowmap/use-cases.toml"));
    render(<SuggestionsPanel found={found} onAdd={onAdd} onClose={() => {}} />);
    await userEvent.click(screen.getByRole("button", { name: "Add POST /pay" }));
    expect(onAdd).toHaveBeenCalledWith("r1");
    expect((await screen.findByRole("alert")).textContent).toBe("could not write .flowmap/use-cases.toml");
  });

  it("says it is reading, then that there is nothing", () => {
    const { rerender } = render(<SuggestionsPanel found={null} onAdd={() => Promise.resolve(null)} onClose={() => {}} />);
    expect(screen.getByRole("status").textContent).toBe("Reading the code…");
    rerender(<SuggestionsPanel found={[]} onAdd={() => Promise.resolve(null)} onClose={() => {}} />);
    expect(screen.getByText(/No routes or queue stages found/)).toBeTruthy();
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
  });

  it("lists the calls Flowmap cannot see into, each with a way to teach it", async () => {
    const onTeach = vi.fn();
    const unknown = [call("a.ts:3", "OpenAI.responses.create"), call("a.ts:9", "OpenAI.files.list")];
    render(<DiagnosticsPanel diag={diag} view={null} stale={null} unknown={unknown} onTeach={onTeach} onClose={() => {}} />);
    expect(screen.getByRole("heading", { name: "Calls Flowmap cannot see into 2" })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Teach openai OpenAI.files.list" }));
    expect(onTeach).toHaveBeenCalledWith(unknown[1]);
  });

  it("says when there are none", () => {
    render(<DiagnosticsPanel diag={diag} view={null} stale={null} unknown={[]} onTeach={() => {}} onClose={() => {}} />);
    expect(screen.getByRole("heading", { name: "Calls Flowmap cannot see into 0" })).toBeTruthy();
    expect(screen.getByText("None: every call out of the workspace is in the catalog.")).toBeTruthy();
  });
});
