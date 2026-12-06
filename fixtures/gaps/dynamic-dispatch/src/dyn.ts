export function run(id: string) {
  const record = (globalThis as any)[id]();
  return record;
}
