// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { isSearchKey, keepsItsKeys } from "./keys";

describe("keepsItsKeys", () => {
  it("is true for a key pressed on a control or inside one, which acts on it itself", () => {
    document.body.innerHTML = `<div id="stage" tabindex="-1"><button id="zoom"><span id="icon"></span></button><input id="name"><div id="node" tabindex="0"></div></div>`;
    for (const id of ["zoom", "icon", "name"]) expect(keepsItsKeys(document.getElementById(id))).toBe(true);
  });

  it("is true inside the outline, a tree that handles Enter itself", () => {
    document.body.innerHTML = `<div id="stage" tabindex="-1"><ul role="tree"><li id="item" role="treeitem" tabindex="0"></li></ul></div>`;
    expect(keepsItsKeys(document.getElementById("item"))).toBe(true);
  });

  it("is false for the stage and a box node, where Enter opens or closes the selected box", () => {
    document.body.innerHTML = `<div id="stage" tabindex="-1"><div id="node" tabindex="0"></div></div>`;
    for (const id of ["stage", "node"]) expect(keepsItsKeys(document.getElementById(id))).toBe(false);
    expect(keepsItsKeys(null)).toBe(false);
  });
});

describe("isSearchKey", () => {
  const key = (init: KeyboardEventInit, target?: Element): KeyboardEvent => {
    const e = new KeyboardEvent("keydown", init);
    if (target) Object.defineProperty(e, "target", { value: target });
    return e;
  };

  it("is true for Cmd or Ctrl with K or F, typing or not", () => {
    const field = document.createElement("input");
    for (const init of [
      { key: "k", metaKey: true },
      { key: "K", ctrlKey: true },
      { key: "f", metaKey: true },
    ])
      expect(isSearchKey(key(init, field))).toBe(true);
  });

  it("is true for / only when not typing in a field", () => {
    expect(isSearchKey(key({ key: "/" }, document.createElement("div")))).toBe(true);
    expect(isSearchKey(key({ key: "/" }, document.createElement("input")))).toBe(false);
    expect(isSearchKey(key({ key: "/" }, document.createElement("textarea")))).toBe(false);
  });

  it("is false for other keys", () => {
    expect(isSearchKey(key({ key: "k" }))).toBe(false);
    expect(isSearchKey(key({ key: "g", metaKey: true }))).toBe(false);
  });
});
