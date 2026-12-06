export async function save(doc: string, opts: { tag: string }) {
  const receipt = await persist(doc, opts.tag);
  return receipt;
}

async function persist(record: string, tag: string) {
  return { id: record.length, tag };
}
