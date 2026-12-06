export class Canvas { lines: string[] = []; }

export function onRender(items: string[]) {
  const canvas = new Canvas();
  paint(canvas, items);
  return canvas;
}

function paint(canvas: Canvas, items: string[]) {
  for (const item of items) addLine(canvas, item);
}

function addLine(canvas: Canvas, item: string) {
  canvas.lines.push(item);
}
