import { embed, stamp } from "./png";

export function onExport(png: string, withScene: boolean) {
  let out = png;
  if (withScene) {
    out = embed(png);
  } else {
    out = stamp(png);
  }
  return out;
}
