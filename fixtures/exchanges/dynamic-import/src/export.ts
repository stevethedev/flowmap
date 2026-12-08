export async function onExport(png: string) {
  const { embed } = await import("./embed");
  const embedded = embed(png);
  return (await import("./embed")).stamp(embedded);
}
