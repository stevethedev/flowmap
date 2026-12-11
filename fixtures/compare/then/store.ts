declare const db: { insert(row: unknown): Promise<{ id: string }> }

export async function persist(record: { title: string }) {
  const receipt = await db.insert(record)
  return receipt
}

export function audit(note: string) {
  return note
}
