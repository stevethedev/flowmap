// label runs once per caller; what it makes inside is one datum per call, but one label:
// the box's work shows once (Rule 2.12).
export function label(text: string) {
  const trimmed = text.trim()
  return wrap(trimmed)
}

function wrap(t: string) {
  return `[${t}]`
}
