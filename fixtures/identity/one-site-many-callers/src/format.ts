// label runs once per caller; what it makes inside is one datum per call, but one label
// (Rule 2.12), and its one call to wrap is one line holding both results (Rule 1.19).
export function label(text: string) {
  const trimmed = text.trim()
  return wrap(trimmed)
}

function wrap(t: string) {
  return `[${t}]`
}
