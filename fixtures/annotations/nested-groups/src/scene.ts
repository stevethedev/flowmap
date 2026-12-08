interface Options {
  type: string;
  data: { elements: string[] };
  config: { theme: string; scale: number };
}

export function exportScene({ data, config }: Options) {
  return draw(data.elements, config.theme);
}

function draw(elements: string[], theme: string) {
  return `${theme}:${elements.join(",")}`;
}
