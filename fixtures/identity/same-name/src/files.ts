export function open() {
  const handle = { id: 1 };
  return handle;
}

export function save(text: string, previous: { id: number }) {
  const handle = { id: previous.id + 1, text };
  return handle;
}
