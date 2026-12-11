declare const db: { insert(row: unknown): Promise<{ id: string }> }

// Since then, only inside this file: persist hands the insert to a helper.
export async function persist(record: { title: string }) {
  return write(record)
}

async function write(record: { title: string }) {
  const receipt = await db.insert(record)
  return receipt
}
