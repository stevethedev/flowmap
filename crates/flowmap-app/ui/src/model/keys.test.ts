// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { fromControl } from "./keys";

describe("fromControl", () => {
  it("is true for a key pressed on a control or inside one, which acts on it itself", () => {
    document.body.innerHTML = `<div id="stage" tabindex="-1"><button id="zoom"><span id="icon"></span></button><input id="name"><div id="node" tabindex="0"></div></div>`;
    for (const id of ["zoom", "icon", "name"]) expect(fromControl(document.getElementById(id))).toBe(true);
  });

  it("is true inside the outline, a tree that handles Enter itself", () => {
    document.body.innerHTML = `<div id="stage" tabindex="-1"><ul role="tree"><li id="item" role="treeitem" tabindex="0"></li></ul></div>`;
    expect(fromControl(document.getElementById("item"))).toBe(true);
  });

  it("is false for the stage and a box node, where Enter opens or closes the selected box", () => {
    document.body.innerHTML = `<div id="stage" tabindex="-1"><div id="node" tabindex="0"></div></div>`;
    for (const id of ["stage", "node"]) expect(fromControl(document.getElementById(id))).toBe(false);
    expect(fromControl(null)).toBe(false);
  });
});
