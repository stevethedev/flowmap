// Keys the stage handles for the whole diagram, and the controls that keep their keys to themselves.

/** Controls, and the outline: a WAI-ARIA tree whose Enter selects its own item. */
const CONTROLS = 'button, input, select, textarea, a[href], [role="tree"]';

/** Whether a key was pressed on a control (or inside one), which acts on it itself. */
export function fromControl(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest(CONTROLS) !== null;
}
