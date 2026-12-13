// @vitest-environment jsdom
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Mark } from "./Mark";

afterEach(cleanup);

const route = (size: number): Element | null => {
  const { container } = render(<Mark size={size} className="test" />);
  return container.querySelector(".mark-route");
};

describe("Mark", () => {
  it("draws heavier strokes at 32 px and below, where the large drawing's close up", () => {
    expect(route(18)?.getAttribute("stroke-width")).toBe("15");
    expect(route(32)?.getAttribute("stroke-width")).toBe("15");
    expect(route(56)?.getAttribute("stroke-width")).toBe("11");
  });

  it("is decoration for screen readers, at the size asked", () => {
    const { container } = render(<Mark size={56} className="empty-mark" />);
    const svg = container.querySelector("svg");
    expect(svg?.getAttribute("aria-hidden")).toBe("true");
    expect(svg?.getAttribute("width")).toBe("56");
    expect(svg?.getAttribute("class")).toBe("mark empty-mark");
  });
});
