// @vitest-environment jsdom
import { cleanup, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { backend } from "../../backend";
import { renderInUi } from "../test-ui";
import { FromCatalog } from "./FromCatalog";

vi.mock("../../backend", () => ({
  backend: {
    provenance: vi.fn(() =>
      Promise.resolve([
        { hit: { site: "stage.ts:18", kind: "exchange", module: "openai", function: "OpenAI.*.*", box_id: "b" }, builtin: false },
        { hit: { site: "app.ts:4", kind: "sink", module: "fastify", function: "FastifyReply.send", box_id: "b" }, builtin: true },
      ]),
    ),
  },
}));

afterEach(cleanup);

describe("FromCatalog", () => {
  it("names the catalog entries behind what is selected, and whose each is", async () => {
    renderInUi(<FromCatalog target={{ kind: "line", asker: "b", answerer: "actor:OpenAI" }} />);
    expect(await screen.findByText("exchange openai OpenAI.*.* (this project)")).toBeTruthy();
    expect(screen.getByText("sink fastify FastifyReply.send (built in)")).toBeTruthy();
    expect(backend.provenance).toHaveBeenCalledWith({ kind: "line", asker: "b", answerer: "actor:OpenAI" }, []);
  });

  it("shows nothing when no entry is behind it", async () => {
    vi.mocked(backend.provenance).mockResolvedValueOnce([]);
    const r = renderInUi(<FromCatalog target={{ kind: "box", id: "b" }} />);
    await vi.waitFor(() => {
      expect(backend.provenance).toHaveBeenCalled();
    });
    expect(r.container.textContent).toBe("");
  });
});
