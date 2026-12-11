declare const db: { insert(row: unknown): Promise<{ id: string }> }

export async function persist(record: { title: string }, user: string) {
  const receipt = await db.insert({ ...record, by: user })
  return receipt
}
