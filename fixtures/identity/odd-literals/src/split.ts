export function split(text: string, by: RegExp, empty: string) {
  const parts = text.split(by)
  return parts.length > 0 ? parts : [empty]
}
