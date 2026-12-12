// @vitest-environment jsdom
import { cleanup, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { DataSet } from "./DataSet";
import { fakeUi, renderInUi } from "./test-ui";

afterEach(cleanup);

describe("a set", () => {
  it("makes each datum a button that traces it", () => {
    renderInUi(<DataSet items={["draft"]} />);
    expect(screen.getByRole("button", { name: "draft" }).title).toBe("Trace draft");
  });

  it("shows data as text where nothing can be traced and no row can be selected, as in the system view's inspector", () => {
    renderInUi(<DataSet items={["draft"]} />, fakeUi({ canTrace: false }));
    expect(screen.queryByRole("button", { name: "draft" })).toBeNull();
    expect(screen.getByText("draft").classList.contains("datum")).toBe(true);
  });
});
