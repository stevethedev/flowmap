import { useCallback, useEffect, useState } from "react";
import { PANEL_KEY, readPanel, type PanelState } from "../model/panel";

/** Storage may be missing or refuse (private windows, quotas): the panel then just forgets. */
function load(): PanelState {
  try {
    return readPanel(window.localStorage.getItem(PANEL_KEY));
  } catch {
    return readPanel(null);
  }
}

/** The side panel's width and whether it is shown, kept between visits. */
export function usePanel(): {
  panel: PanelState;
  setWidth: (w: number) => void;
  toggleShown: () => void;
  show: () => void;
} {
  const [panel, setPanel] = useState<PanelState>(load);
  useEffect(() => {
    try {
      window.localStorage.setItem(PANEL_KEY, JSON.stringify(panel));
    } catch {
      // Not kept: the next visit starts from the default.
    }
  }, [panel]);
  const setWidth = useCallback((width: number): void => {
    setPanel((p) => ({ ...p, width }));
  }, []);
  const toggleShown = useCallback((): void => {
    setPanel((p) => ({ ...p, shown: !p.shown }));
  }, []);
  const show = useCallback((): void => {
    setPanel((p) => (p.shown ? p : { ...p, shown: true }));
  }, []);
  return { panel, setWidth, toggleShown, show };
}
