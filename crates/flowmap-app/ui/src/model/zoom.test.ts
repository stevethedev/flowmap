import { describe, expect, it } from "vitest";
import { LEVELS, MINIMAP_BOXES, levelOf, showsMinimap, shownLevel } from "./zoom";

describe("the zoom level", () => {
  it("is Overview below 0.45, Reading to 0.9, and Detail above", () => {
    expect(levelOf(0.05)).toBe("overview");
    expect(levelOf(0.449)).toBe("overview");
    expect(levelOf(LEVELS.reading)).toBe("reading");
    expect(levelOf(0.7)).toBe("reading");
    expect(levelOf(LEVELS.detail)).toBe("reading");
    expect(levelOf(0.901)).toBe("detail");
    expect(levelOf(2.5)).toBe("detail");
  });
});

describe("the level an item shows", () => {
  it("is the zoom's level for an item neither selected nor traced", () => {
    expect(shownLevel("overview", { selected: false, mark: "plain" })).toBe("overview");
    expect(shownLevel("reading", { selected: false, mark: "faded" })).toBe("reading");
  });

  it("is always Detail for a selected item", () => {
    expect(shownLevel("overview", { selected: true, mark: "plain" })).toBe("detail");
    expect(shownLevel("reading", { selected: true, mark: "faded" })).toBe("detail");
  });

  it("is always Detail for an item on the traced datum's path", () => {
    expect(shownLevel("overview", { selected: false, mark: "datum" })).toBe("detail");
    expect(shownLevel("reading", { selected: false, mark: "path" })).toBe("detail");
  });
});

describe("the minimap", () => {
  it("shows at Overview on a large view only", () => {
    expect(showsMinimap(MINIMAP_BOXES, "overview")).toBe(true);
    expect(showsMinimap(MINIMAP_BOXES - 1, "overview")).toBe(false);
    expect(showsMinimap(500, "reading")).toBe(false);
    expect(showsMinimap(500, "detail")).toBe(false);
  });
});
