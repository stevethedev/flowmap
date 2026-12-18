// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Rank, SuggestedUseCase } from "../../types";
import { SuggestionsPanel } from "./SuggestionsPanel";

afterEach(cleanup);

const s = (id: string, title: string, over: Partial<SuggestedUseCase> = {}): SuggestedUseCase => ({
  id,
  title,
  entry: `api/${id}.ts#f`,
  actor: "Client",
  site: null,
  at: `api/${id}.ts:4`,
  package: null,
  added: null,
  ...over,
});
const found = [
  s("pay", "POST /pay"),
  s("health", "GET /health"),
  s("email", "Send email", { actor: "Queue", package: "@shop/worker", at: "worker/email.ts:9" }),
  s("users", "GET /users", { added: "get-users" }),
];

type Fake = ReturnType<typeof vi.fn>;

function setup(
  over: {
    ranks?: ReadonlyMap<string, Rank>;
    progress?: { done: number; total: number } | null;
    tried?: string | null;
    busy?: boolean;
  } = {},
): Record<"onTry" | "onBack" | "onAdd" | "onOpen", Fake> {
  const onTry = vi.fn((_id: string) => Promise.resolve(null));
  const onBack = vi.fn();
  const onAdd = vi.fn((_ids: string[]) => Promise.resolve(null));
  const onOpen = vi.fn();
  render(
    <SuggestionsPanel
      found={found}
      ranks={over.ranks ?? new Map()}
      progress={over.progress ?? null}
      tried={over.tried ?? null}
      busy={over.busy ?? false}
      onTry={onTry}
      onBack={onBack}
      onAdd={onAdd}
      onOpen={onOpen}
      onClose={() => {}}
    />,
  );
  return { onTry, onBack, onAdd, onOpen };
}

describe("SuggestionsPanel", () => {
  it("groups by package or folder, and filters", async () => {
    setup();
    expect(screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent)).toEqual(["@shop/worker 1", "api 3"]);
    await userEvent.type(screen.getByLabelText("Filter"), "email");
    expect(screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent)).toEqual(["@shop/worker 1"]);
  });

  it("puts what reaches most first with its reach, small flows last, and counts while it ranks", () => {
    const ranks = new Map<string, Rank>([
      ["health", { actors: ["Client"], queues: 0, lines: 1 }],
      ["pay", { actors: ["Client", "Database", "Stripe"], queues: 0, lines: 18 }],
    ]);
    setup({ ranks, progress: { done: 2, total: 4 } });
    const api = screen.getByRole("region", { name: "api" });
    expect(
      within(api)
        .getAllByRole("listitem")
        .map((li) => li.querySelector("strong")?.textContent),
    ).toEqual(["POST /pay", "GET /users", "GET /health"]);
    expect(within(api).getByText("Database · Stripe · 18 lines")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("Analyzing 2/4");
  });

  it("opens a use case already added instead of adding it again", async () => {
    const { onOpen } = setup();
    expect(screen.queryByRole("button", { name: "Add GET /users" })).toBeNull();
    expect(screen.queryByRole("checkbox", { name: "Choose GET /users" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Open GET /users" }));
    expect(onOpen).toHaveBeenCalledWith("get-users");
  });

  it("adds several chosen at once", async () => {
    const { onAdd } = setup();
    expect(screen.queryByRole("button", { name: /Add \d+ chosen/ })).toBeNull();
    await userEvent.click(screen.getByRole("checkbox", { name: "Choose POST /pay" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Choose Send email" }));
    await userEvent.click(screen.getByRole("button", { name: "Add 2 chosen" }));
    expect(onAdd).toHaveBeenCalledWith(["pay", "email"]);
  });

  it("adds only the chosen still found and not added since", async () => {
    const onAdd = vi.fn((_ids: string[]) => Promise.resolve(null));
    const panel = (list: SuggestedUseCase[]): React.JSX.Element => (
      <SuggestionsPanel
        found={list}
        ranks={new Map()}
        progress={null}
        tried={null}
        busy={false}
        onTry={vi.fn()}
        onBack={vi.fn()}
        onAdd={onAdd}
        onOpen={vi.fn()}
        onClose={() => {}}
      />
    );
    const { rerender } = render(panel(found));
    await userEvent.click(screen.getByRole("checkbox", { name: "Choose POST /pay" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Choose Send email" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Choose GET /health" }));
    rerender(panel(found.filter((x) => x.id !== "health").map((x) => (x.id === "pay" ? { ...x, added: "post-pay" } : x))));
    await userEvent.click(screen.getByRole("button", { name: "Add 1 chosen" }));
    expect(onAdd).toHaveBeenCalledWith(["email"]);
  });

  it("tries one before adding it, and says what failed", async () => {
    const { onTry, onAdd } = setup();
    onTry.mockResolvedValueOnce("entry api/pay.ts#f not found");
    await userEvent.click(screen.getByRole("button", { name: "Try POST /pay" }));
    expect(onTry).toHaveBeenCalledWith("pay");
    expect((await screen.findByRole("alert")).textContent).toBe("entry api/pay.ts#f not found");
    cleanup();
    const second = setup({ tried: "pay" });
    const banner = screen.getByRole("region", { name: "Trying" });
    expect(within(banner).getByText("Preview, not saved")).toBeTruthy();
    await userEvent.click(within(banner).getByRole("button", { name: "Add POST /pay" }));
    expect(second.onAdd).toHaveBeenCalledWith(["pay"]);
    await userEvent.click(within(banner).getByRole("button", { name: "Back" }));
    expect(second.onBack).toHaveBeenCalled();
    expect(onAdd).not.toHaveBeenCalled();
  });

  it("offers Open, not Add, while trying one already added", async () => {
    const { onOpen, onAdd } = setup({ tried: "users" });
    const banner = screen.getByRole("region", { name: "Trying" });
    expect(within(banner).queryByRole("button", { name: "Add GET /users" })).toBeNull();
    await userEvent.click(within(banner).getByRole("button", { name: "Open GET /users" }));
    expect(onOpen).toHaveBeenCalledWith("get-users");
    expect(onAdd).not.toHaveBeenCalled();
  });

  it("tries nothing while a use case is analyzed", async () => {
    const { onTry } = setup({ busy: true });
    const button = screen.getByRole("button", { name: "Try POST /pay" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
    await userEvent.click(button);
    expect(onTry).not.toHaveBeenCalled();
  });

  it("says it is reading, then that there is nothing", () => {
    const props = {
      ranks: new Map(),
      progress: null,
      tried: null,
      busy: false,
      onTry: vi.fn(),
      onBack: vi.fn(),
      onAdd: vi.fn(),
      onOpen: vi.fn(),
    };
    const { rerender } = render(<SuggestionsPanel found={null} {...props} onClose={() => {}} />);
    expect(screen.getByRole("status").textContent).toBe("Reading the code…");
    rerender(<SuggestionsPanel found={[]} {...props} onClose={() => {}} />);
    expect(screen.getByText(/No routes or queue stages found/)).toBeTruthy();
  });
});
