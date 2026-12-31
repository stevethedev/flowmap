// How data and exchanges read on screen: sets in braces, ∅ for nothing (design: Labels).

export const EMPTY = "∅";

/** `{a, b, c, +4}`: at most `max` items, then how many more. */
export function fmtSet(items: readonly string[], max = 3): string {
  if (items.length === 0) return EMPTY;
  const shown = items.slice(0, max);
  const more = items.length - shown.length;
  return `{${shown.join(", ")}${more > 0 ? `, +${more}` : ""}}`;
}

export function edgeLabel(given: readonly string[], got: readonly string[]): [string, string] {
  return [`Exchange ${fmtSet(given)}`, `For ${fmtSet(got)}`];
}

/** `when …`, cut to fit a label. */
export function whenLabel(when: string | null): string | null {
  if (!when) return null;
  return when.length > 40 ? `when ${when.slice(0, 39)}…` : `when ${when}`;
}

/** One run of a message: plain text, or words the message put between backticks. */
export interface Span {
  readonly text: string;
  readonly code: boolean;
}

/** A message from the core split at its backticks, so `name` can show as code; an unclosed backtick stays text. */
export function codeSpans(s: string): Span[] {
  const parts = s.split("`");
  // An even count of parts means the last backtick has no partner: it and what follows are text.
  const tail = parts.length % 2 === 0 ? `\`${parts.pop() ?? ""}` : "";
  const out: Span[] = [];
  const push = (text: string, code: boolean): void => {
    if (text === "") return;
    const last = out.at(-1);
    if (last && !last.code && !code) out[out.length - 1] = { text: last.text + text, code: false };
    else out.push({ text, code });
  };
  parts.forEach((p, i) => {
    push(p, i % 2 === 1);
  });
  push(tail, false);
  return out;
}
