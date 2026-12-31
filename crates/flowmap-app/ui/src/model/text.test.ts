import { describe, expect, it } from "vitest";
import { codeSpans } from "./text";

describe("codeSpans", () => {
  it("splits text into plain runs and the words between backticks", () => {
    expect(codeSpans("`legacy` matches nothing in `src/`")).toEqual([
      { text: "legacy", code: true },
      { text: " matches nothing in ", code: false },
      { text: "src/", code: true },
    ]);
  });

  it("leaves text without backticks whole", () => {
    expect(codeSpans("holds nothing")).toEqual([{ text: "holds nothing", code: false }]);
    expect(codeSpans("")).toEqual([]);
  });

  it("keeps an unclosed backtick as plain text and drops empty pairs", () => {
    expect(codeSpans("a `b")).toEqual([{ text: "a `b", code: false }]);
    expect(codeSpans("x `` y")).toEqual([{ text: "x  y", code: false }]);
  });
});
