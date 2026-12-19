// Visible when it runs: it asks the Server.
export async function sendDigest(): Promise<Response> {
  return fetch('/digest')
}
