export async function upload(body: string) {
  const response = await fetch("/api/import", { method: "POST", body });
  const receipt = await response.json();
  return receipt;
}
