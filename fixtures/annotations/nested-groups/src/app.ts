import { exportScene } from "./scene";

export function onExport(elements: string[], theme: string) {
  return exportScene({ type: "png", data: { elements }, config: { theme, scale: 2 } });
}
