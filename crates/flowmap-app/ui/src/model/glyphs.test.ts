import { describe, expect, it } from "vitest";
import type { BoxKind } from "../types";
import { type Glyph, glyphOf, KIND_NAME } from "./glyphs";

const actor = (label: string): Glyph | null => glyphOf({ kind: "actor", label });

describe("glyphOf", () => {
  it("draws an actor by its role", () => {
    expect(actor("User")).toBe("person");
    expect(actor("Host")).toBe("window");
    expect(actor("Client")).toBe("browser");
    expect(actor("Server")).toBe("rack");
    expect(actor("Database")).toBe("cylinder");
    expect(actor("Queue")).toBe("bars");
  });

  it("reads the role from the name before the first dot", () => {
    expect(actor("Database.enrichmentReview")).toBe("cylinder");
    expect(actor("Queue.enrichment")).toBe("bars");
  });

  it("draws any other actor as a cloud, matching roles exactly", () => {
    expect(actor("OpenAI")).toBe("cloud");
    expect(actor("Users")).toBe("cloud");
    expect(actor("user")).toBe("cloud");
    expect(actor("")).toBe("cloud");
    // A name the code chose must not reach Object's own keys.
    expect(actor("constructor")).toBe("cloud");
    expect(actor("toString.x")).toBe("cloud");
  });

  it("gives folders, files and stores their glyph, and leaves the rest to their shape", () => {
    const of = (kind: Exclude<BoxKind, "actor">): Glyph | null => glyphOf({ kind, label: "x" });
    expect(of("folder")).toBe("folder");
    expect(of("file")).toBe("file");
    expect(of("store")).toBe("drawer");
    expect(of("function")).toBeNull();
    expect(of("usecase")).toBeNull();
    expect(of("system")).toBeNull();
  });
});

describe("KIND_NAME", () => {
  it("names a use case in words", () => {
    expect(KIND_NAME.usecase).toBe("use case");
  });
});
