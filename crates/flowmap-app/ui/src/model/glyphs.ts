import type { BoxKind, VisibleBox } from "../types";

/** The small pictures boxes carry (design: Visual design, Colour and shape). */
export type Glyph = "person" | "window" | "browser" | "rack" | "cylinder" | "bars" | "cloud" | "folder" | "file" | "drawer";

/** An actor's picture by its role: the part of its id after `actor:` and before the first ".". */
const ROLE: ReadonlyMap<string, Glyph> = new Map([
  ["User", "person"],
  ["Host", "window"],
  ["Client", "browser"],
  ["Server", "rack"],
  ["Database", "cylinder"],
  ["Queue", "bars"],
]);

const ACTOR = "actor:";

/** An actor no role names: a service reached through a plug. */
const OTHER_ACTOR: Glyph = "cloud";

const BY_KIND: Readonly<Record<Exclude<BoxKind, "actor">, Glyph | null>> = {
  system: null,
  usecase: null,
  // Its dashed border says a person named it.
  group: null,
  function: null,
  folder: "folder",
  file: "file",
  store: "drawer",
};

/** The picture a box draws, or null for kinds whose shape says enough. */
export function glyphOf(b: Pick<VisibleBox, "kind" | "id">): Glyph | null {
  if (b.kind !== "actor") return BY_KIND[b.kind];
  // The id, not the label: the system view labels `actor:Database.x` as "Database: x".
  const name = b.id.startsWith(ACTOR) ? b.id.slice(ACTOR.length) : b.id;
  return ROLE.get(name.split(".", 1)[0] ?? "") ?? OTHER_ACTOR;
}

/** What a screen reader says before a box's label, since glyphs and shapes are hidden from it. */
export const KIND_NAME: Readonly<Record<BoxKind, string>> = {
  system: "system",
  usecase: "use case",
  group: "group",
  folder: "folder",
  file: "file",
  function: "function",
  store: "store",
  actor: "actor",
};
