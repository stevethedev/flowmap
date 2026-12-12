// Keys the stage handles for the whole diagram, and the controls that keep their keys to themselves.

/** Controls, and the outline: a WAI-ARIA tree whose Enter selects its own item. */
const OWN_KEYS = 'button, input, select, textarea, a[href], [role="tree"]';

/** Whether a key was pressed on a control or in the outline (or inside one), which acts on it itself. */
export function keepsItsKeys(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest(OWN_KEYS) !== null;
}
