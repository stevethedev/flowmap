// The service calls what it makes `result`; the caller calls it `profile`.
export async function fetchUser(id: string) {
  const result = { id, name: `user ${id}` }
  return result
}
