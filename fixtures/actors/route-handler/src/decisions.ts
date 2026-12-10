export async function saveDecision(id: string) {
  const record = { id, at: Date.now() }
  return record
}
