// Keys the stage handles for the whole diagram, and the controls that keep their keys to themselves.

/** Controls, and the outline: a WAI-ARIA tree whose Enter selects its own item. */
const OWN_KEYS = 'button, input, select, textarea, a[href], [role="tree"]';

/** Whether a key was pressed on a control or in the outline (or inside one), which acts on it itself. */
export function keepsItsKeys(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest(OWN_KEYS) !== null;
}

/** Whether a key opens search (design: Search): Cmd or Ctrl with K or F, or `/` when not typing in a field. */
export function isSearchKey(e: KeyboardEvent): boolean {
  const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
  const key = e.key.toLowerCase();
  return ((e.metaKey || e.ctrlKey) && (key === "k" || key === "f")) || (e.key === "/" && !typing);
}
