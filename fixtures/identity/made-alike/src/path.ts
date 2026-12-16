// strict reaches decode through loose, so the two paths split four calls up: the last three
// calls before decode are the same, and its url is the same. decode is walked once.
export function loose(url: string) {
  return clean(url)
}

export function strict(url: string) {
  return loose(url)
}

function clean(url: string) {
  return normalize(url)
}

function normalize(url: string) {
  return decode(url)
}

function decode(raw: string) {
  const decoded = raw.trim()
  return decoded
}
